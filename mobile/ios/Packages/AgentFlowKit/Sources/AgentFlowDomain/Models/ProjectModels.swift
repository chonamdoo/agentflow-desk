import Foundation

public struct ProjectSessionSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let projectId: String
    public let title: String
    public let status: String
    public let role: String
    public let provider: String?
    public let model: String?
    public let updatedAt: Date?
    public let afRun: String?
    public let linkedCardState: CardState?

    public init(
        id: String,
        projectId: String,
        title: String,
        status: String,
        role: String = "agent",
        provider: String? = nil,
        model: String? = nil,
        updatedAt: Date? = nil,
        afRun: String? = nil,
        linkedCardState: CardState? = nil
    ) {
        self.id = id
        self.projectId = projectId
        self.title = title
        self.status = status
        self.role = role
        self.provider = provider
        self.model = model
        self.updatedAt = updatedAt
        self.afRun = afRun
        self.linkedCardState = linkedCardState
    }

    public static func isActiveTurnStatus(_ rawStatus: String?) -> Bool {
        guard let normalized = rawStatus?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() else {
            return false
        }
        return normalized == "running" || normalized == "starting" || normalized == "queued"
    }

    public static func isTerminalTurnStatus(_ rawStatus: String?) -> Bool {
        guard let normalized = rawStatus?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() else {
            return false
        }
        switch normalized {
        case "completed", "done", "failed", "error", "stopped", "interrupted":
            return true
        default:
            return false
        }
    }

    public var isActiveTurn: Bool {
        Self.isActiveTurnStatus(status)
    }

    public var isTerminalStatus: Bool {
        Self.isTerminalTurnStatus(status)
    }

    public var statusLabelKo: String {
        switch status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "running", "starting", "queued":
            return "실행 중"
        case "completed", "done":
            return "완료"
        case "stopped", "interrupted":
            return "중단"
        case "failed", "error":
            return "오류"
        default:
            return "대기"
        }
    }

    public var statusTone: StatusTone {
        switch status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "running", "starting", "queued":
            return .running
        case "completed", "done":
            return .done
        case "stopped", "interrupted":
            return .idle
        case "failed", "error":
            return .failed
        case "waiting", "needs_you", "waiting_approval":
            return .needs
        default:
            return .idle
        }
    }

    public func withLinkedCardState(_ linkedCardState: CardState?) -> ProjectSessionSummary {
        ProjectSessionSummary(
            id: id,
            projectId: projectId,
            title: title,
            status: status,
            role: role,
            provider: provider,
            model: model,
            updatedAt: updatedAt,
            afRun: afRun,
            linkedCardState: linkedCardState
        )
    }
}

public struct ProjectSessionMessage: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let role: BotChatRole
    public let content: String
    public let createdAt: Date?
    public let isError: Bool

    public init(
        id: String,
        role: BotChatRole,
        content: String,
        createdAt: Date? = nil,
        isError: Bool = false
    ) {
        self.id = id
        self.role = role
        self.content = content
        self.createdAt = createdAt
        self.isError = isError
    }
}

public struct ProjectSessionDetail: Codable, Sendable, Equatable, Hashable {
    public let session: ProjectSessionSummary
    public let messages: [ProjectSessionMessage]
    public let hasResolvedCardState: Bool

    public init(
        session: ProjectSessionSummary,
        messages: [ProjectSessionMessage] = [],
        hasResolvedCardState: Bool = false
    ) {
        self.session = session
        self.messages = messages
        self.hasResolvedCardState = hasResolvedCardState
    }
}

public struct ProjectSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let name: String
    public let path: String
    public let activeSessions: Int
    public let needsYouCount: Int
    public let cardState: CardState
    public let defaultProvider: String?
    public let defaultModel: String?
    public let sessions: [ProjectSessionSummary]

    public init(
        id: String,
        name: String,
        path: String,
        activeSessions: Int,
        needsYouCount: Int,
        cardState: CardState,
        defaultProvider: String? = nil,
        defaultModel: String? = nil,
        sessions: [ProjectSessionSummary] = []
    ) {
        self.id = id
        self.name = name
        self.path = path
        self.activeSessions = activeSessions
        self.needsYouCount = needsYouCount
        self.cardState = cardState
        self.defaultProvider = defaultProvider
        self.defaultModel = defaultModel
        self.sessions = sessions
    }
}

public struct IssueSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let projectId: String
    public let number: Int
    public let title: String
    public let cardState: CardState
    public let assignee: String?

    public init(
        id: String,
        projectId: String,
        number: Int,
        title: String,
        cardState: CardState,
        assignee: String? = nil
    ) {
        self.id = id
        self.projectId = projectId
        self.number = number
        self.title = title
        self.cardState = cardState
        self.assignee = assignee
    }
}

public struct EstopState: Codable, Sendable, Equatable, Hashable {
    public let active: Bool
    public let estopEpoch: Int
    public let reason: String?
    public let updatedAt: Date?

    public init(active: Bool, estopEpoch: Int, reason: String? = nil, updatedAt: Date? = nil) {
        self.active = active
        self.estopEpoch = estopEpoch
        self.reason = reason
        self.updatedAt = updatedAt
    }

    public static let inactive = EstopState(active: false, estopEpoch: 0)
}

public struct OrchestratorPromptReceipt: Sendable, Equatable, Hashable {
    public let sessionId: String?
    public let turnId: String?
    public let status: String

    public init(sessionId: String?, turnId: String? = nil, status: String) {
        self.sessionId = sessionId
        self.turnId = turnId
        self.status = status
    }
}

public struct OrchestratorMessage: Identifiable, Codable, Sendable, Equatable, Hashable {
    public enum Role: String, Codable, Sendable, Equatable, Hashable {
        case user
        case orchestrator
        case system
    }

    public let id: String
    public let role: Role
    public let text: String
    public let timestamp: Date
    public let isError: Bool

    public init(id: String, role: Role, text: String, timestamp: Date, isError: Bool = false) {
        self.id = id
        self.role = role
        self.text = text
        self.timestamp = timestamp
        self.isError = isError
    }
}
