import Foundation

public struct BotSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let slug: String
    public let displayName: String
    public let role: String
    public let state: BotCharacterState
    public let cardState: CardState
    public let autonomyLevel: Int
    public let policyEpoch: Int
    public let pendingApprovals: Int
    public let activeRunId: String?
    public let avatarURL: URL?

    public init(
        id: String,
        slug: String,
        displayName: String,
        role: String,
        state: BotCharacterState,
        cardState: CardState,
        autonomyLevel: Int,
        policyEpoch: Int,
        pendingApprovals: Int,
        activeRunId: String? = nil,
        avatarURL: URL? = nil
    ) {
        self.id = id
        self.slug = slug
        self.displayName = displayName
        self.role = role
        self.state = state
        self.cardState = cardState
        self.autonomyLevel = autonomyLevel
        self.policyEpoch = policyEpoch
        self.pendingApprovals = pendingApprovals
        self.activeRunId = activeRunId
        self.avatarURL = avatarURL
    }

    public var visualIdentity: BotVisualIdentity {
        BotVisualIdentity.derived(from: slug.isEmpty ? id : slug)
    }

    public var approvalMode: ApprovalMode {
        ApprovalMode(autonomyLevel: autonomyLevel)
    }
}

public struct BotRunStep: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let seq: Int
    public let kind: String
    public let state: String

    public init(id: String, seq: Int, kind: String, state: String) {
        self.id = id
        self.seq = seq
        self.kind = kind
        self.state = state
    }
}

public struct DeliverableReceipt: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let runId: String
    public let type: String
    public let artifactSha256: String
    public let sealedSha256: String?
    public let gitSha: String?
    public let verifiedChecks: [String]
    public let unverifiedChecks: [String]
    public let sealedAt: Date?

    public init(
        id: String,
        runId: String,
        type: String,
        artifactSha256: String,
        sealedSha256: String?,
        gitSha: String? = nil,
        verifiedChecks: [String] = [],
        unverifiedChecks: [String] = [],
        sealedAt: Date? = nil
    ) {
        self.id = id
        self.runId = runId
        self.type = type
        self.artifactSha256 = artifactSha256
        self.sealedSha256 = sealedSha256
        self.gitSha = gitSha
        self.verifiedChecks = verifiedChecks
        self.unverifiedChecks = unverifiedChecks
        self.sealedAt = sealedAt
    }

    public var primaryActionLabelKo: String {
        UserFacingCopy.deliverableActionLabelKo(self)
    }
}

public struct AuthoritySummary: Sendable, Equatable, Hashable {
    public let title: String
    public let runId: String
    public let sha256: String
    public let gitSha: String?
    public let facts: [AuthorityFact]
    public let diagnosticFacts: [AuthorityFact]
    public let exitCode: AfExitCode?

    public init(
        title: String,
        runId: String,
        sha256: String,
        gitSha: String? = nil,
        facts: [AuthorityFact],
        diagnosticFacts: [AuthorityFact] = [],
        exitCode: AfExitCode? = nil
    ) {
        self.title = title
        self.runId = runId
        self.sha256 = sha256
        self.gitSha = gitSha
        self.facts = facts
        self.diagnosticFacts = diagnosticFacts
        self.exitCode = exitCode
    }
}

public struct AuthorityFact: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let label: String
    public let value: String

    public init(id: String? = nil, label: String, value: String) {
        self.id = id ?? label
        self.label = label
        self.value = value
    }
}

public struct BotProseOutput: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let agentName: String
    public let text: String
    public let timestamp: Date

    public init(id: String, agentName: String, text: String, timestamp: Date) {
        self.id = id
        self.agentName = agentName
        self.text = text
        self.timestamp = timestamp
    }
}

public struct DiffHunkLine: Identifiable, Sendable, Equatable, Hashable {
    public enum Kind: String, Sendable, Equatable, Hashable {
        case context
        case addition
        case deletion
    }

    public let id: String
    public let oldLine: Int?
    public let newLine: Int?
    public let kind: Kind
    public let text: String

    public init(id: String, oldLine: Int?, newLine: Int?, kind: Kind, text: String) {
        self.id = id
        self.oldLine = oldLine
        self.newLine = newLine
        self.kind = kind
        self.text = text
    }
}

public struct DiffFile: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let path: String
    public let additions: Int
    public let deletions: Int
    public let lines: [DiffHunkLine]

    public init(id: String? = nil, path: String, additions: Int, deletions: Int, lines: [DiffHunkLine]) {
        self.id = id ?? path
        self.path = path
        self.additions = additions
        self.deletions = deletions
        self.lines = lines
    }
}

public struct McpInstallSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let installId: String
    public let titleKo: String
    public let transport: String
    public let riskTier: String
    public let pinnedVersion: String
    public let enabled: Bool
    public let targetBotIds: [String]
    public let lastTestOk: Bool?
    public let lastToolCount: Int?

    public var id: String { installId }

    public init(
        installId: String,
        titleKo: String,
        transport: String,
        riskTier: String,
        pinnedVersion: String,
        enabled: Bool,
        targetBotIds: [String],
        lastTestOk: Bool? = nil,
        lastToolCount: Int? = nil
    ) {
        self.installId = installId
        self.titleKo = titleKo
        self.transport = transport
        self.riskTier = riskTier
        self.pinnedVersion = pinnedVersion
        self.enabled = enabled
        self.targetBotIds = targetBotIds
        self.lastTestOk = lastTestOk
        self.lastToolCount = lastToolCount
    }

    public func isAttached(toBot botId: String) -> Bool {
        enabled && targetBotIds.contains(botId)
    }

    public var healthLabelKo: String {
        if lastTestOk == true {
            return "정상 · \(lastToolCount ?? 0)도구"
        }
        if lastTestOk == false {
            return "연결 오류"
        }
        return "미점검"
    }
}
