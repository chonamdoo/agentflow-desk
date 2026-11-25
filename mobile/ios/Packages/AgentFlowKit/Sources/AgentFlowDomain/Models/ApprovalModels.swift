import Foundation

public enum ApprovalResolution: String, Codable, Sendable, Equatable, Hashable {
    case approve
    case deny
    case narrowScope = "narrow_scope"
}

public enum MobileCapabilityAction: String, CaseIterable, Sendable, Equatable, Hashable {
    case sendApproval
    case writeExternalApproval
    case financialApproval
    case destructiveApproval
    case estopRelease
    case editGuards
    case readVaultPlaintext
    case rawBackup
    case voiceApproval

    public func isAllowed(biometricVerified: Bool) -> Bool {
        switch self {
        case .sendApproval, .writeExternalApproval:
            return true
        case .financialApproval, .destructiveApproval, .estopRelease:
            return biometricVerified
        case .editGuards, .readVaultPlaintext, .rawBackup, .voiceApproval:
            return false
        }
    }
}

public enum ApprovalSource: String, Codable, Sendable, Equatable, Hashable {
    case botApproval = "bot_approval"
    case decisionInbox = "decision_inbox"
}

public struct ApprovalRequest: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let cardId: String?
    public let source: ApprovalSource
    public let botId: String
    public let botName: String
    public let runId: String
    public let actionId: String
    public let actionClass: ActionClass
    public let title: String
    public let authorityTool: String
    public let authorityTarget: String
    public let payloadSha256: String
    public let botExplanation: String
    public let reversible: Bool
    public let tainted: Bool
    public let policyEpoch: Int
    public let createdAt: Date
    public let expiresAt: Date
    public let narrowerOptionLabel: String?

    public init(
        id: String,
        cardId: String? = nil,
        source: ApprovalSource = .botApproval,
        botId: String,
        botName: String,
        runId: String,
        actionId: String,
        actionClass: ActionClass,
        title: String,
        authorityTool: String,
        authorityTarget: String,
        payloadSha256: String,
        botExplanation: String,
        reversible: Bool,
        tainted: Bool,
        policyEpoch: Int,
        createdAt: Date,
        expiresAt: Date,
        narrowerOptionLabel: String? = nil
    ) {
        self.id = id
        self.cardId = cardId
        self.source = source
        self.botId = botId
        self.botName = botName
        self.runId = runId
        self.actionId = actionId
        self.actionClass = actionClass
        self.title = title
        self.authorityTool = authorityTool
        self.authorityTarget = authorityTarget
        self.payloadSha256 = payloadSha256
        self.botExplanation = botExplanation
        self.reversible = reversible
        self.tainted = tainted
        self.policyEpoch = policyEpoch
        self.createdAt = createdAt
        self.expiresAt = expiresAt
        self.narrowerOptionLabel = narrowerOptionLabel
    }

    public var requiresBiometric: Bool {
        actionClass.requiresBiometricOnMobile || !reversible
    }

    public var orderedActionButtons: [ApprovalResolution] {
        if narrowerOptionLabel != nil {
            return [.deny, .narrowScope, .approve]
        }
        return [.deny, .approve]
    }

    public func isExpired(at now: Date) -> Bool {
        now >= expiresAt
    }

    public static func sortNarrowFirst(_ items: [ApprovalRequest]) -> [ApprovalRequest] {
        items.sorted { lhs, rhs in
            if lhs.requiresBiometric != rhs.requiresBiometric {
                return lhs.requiresBiometric && !rhs.requiresBiometric
            }
            if lhs.tainted != rhs.tainted {
                return lhs.tainted && !rhs.tainted
            }
            if lhs.actionClass.riskRank != rhs.actionClass.riskRank {
                return lhs.actionClass.riskRank < rhs.actionClass.riskRank
            }
            if lhs.expiresAt != rhs.expiresAt {
                return lhs.expiresAt < rhs.expiresAt
            }
            return lhs.id < rhs.id
        }
    }
}

public struct ApprovalOutcome: Sendable, Equatable {
    public let approvalId: String
    public let decision: ApprovalResolution
    public let acceptedByServer: Bool
    public let refusalCode: String?
    public let message: String

    public init(
        approvalId: String,
        decision: ApprovalResolution,
        acceptedByServer: Bool,
        refusalCode: String? = nil,
        message: String
    ) {
        self.approvalId = approvalId
        self.decision = decision
        self.acceptedByServer = acceptedByServer
        self.refusalCode = refusalCode
        self.message = message
    }
}
