import Foundation

public struct ProjectSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let name: String
    public let path: String
    public let activeSessions: Int
    public let needsYouCount: Int
    public let cardState: CardState

    public init(
        id: String,
        name: String,
        path: String,
        activeSessions: Int,
        needsYouCount: Int,
        cardState: CardState
    ) {
        self.id = id
        self.name = name
        self.path = path
        self.activeSessions = activeSessions
        self.needsYouCount = needsYouCount
        self.cardState = cardState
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

    public init(id: String, role: Role, text: String, timestamp: Date) {
        self.id = id
        self.role = role
        self.text = text
        self.timestamp = timestamp
    }
}
