import Foundation

public enum ApprovalResolution: String, Codable, Sendable, Equatable, Hashable {
    case approve
    case deny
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
    case sessionTool = "session_tool"
    case stoppedRun = "stopped_run"
}

public struct SessionToolBinding: Codable, Sendable, Equatable, Hashable {
    public let host: RemoteHostProfile
    public let approvalId: String
    public let turnId: String
    public let risk: String
    public let mobileApprovable: Bool
    public let securityWarning: String?
    public let isPlanApproval: Bool
    public let isEmptyPlanApproval: Bool
    public let turnHasNonEmptyPlan: Bool

    public init(
        host: RemoteHostProfile,
        approvalId: String,
        turnId: String,
        risk: String,
        mobileApprovable: Bool,
        securityWarning: String? = nil,
        isPlanApproval: Bool = false,
        isEmptyPlanApproval: Bool = false,
        turnHasNonEmptyPlan: Bool = true
    ) {
        self.host = host
        self.approvalId = approvalId
        self.turnId = turnId
        self.risk = risk
        self.mobileApprovable = mobileApprovable
        let trimmedWarning = securityWarning?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.securityWarning = (trimmedWarning?.isEmpty == false) ? trimmedWarning : nil
        self.isPlanApproval = isPlanApproval
        self.isEmptyPlanApproval = isEmptyPlanApproval
        self.turnHasNonEmptyPlan = turnHasNonEmptyPlan
    }

    public var allowsSessionAutoApprove: Bool {
        securityWarning == nil
    }

    public var mayApprove: Bool {
        if isPlanApproval && (isEmptyPlanApproval || !turnHasNonEmptyPlan) {
            return false
        }
        return mobileApprovable && (risk == "low" || risk == "medium")
    }
}

/// An amount the server recorded for an approval. `display` is built server-side (ko-KR).
public struct ApprovalAmount: Codable, Sendable, Equatable, Hashable {
    public let minor: Int
    public let currency: String
    public let display: String

    public init(minor: Int, currency: String, display: String) {
        self.minor = minor
        self.currency = currency
        self.display = display
    }
}

/// The server-verified facts shown in the 검증 요약 card. `tool`, `target` and `amount` exist only
/// when the code that created the approval recorded them; nothing here comes from bot prose.
public struct ApprovalSummary: Codable, Sendable, Equatable, Hashable {
    public let tool: String?
    public let target: String?
    public let amount: ApprovalAmount?
    public let actionClass: ActionClass
    public let sha256: String
    public let epoch: Int
    public let botName: String
    public let createdAt: Date

    public init(
        tool: String? = nil,
        target: String? = nil,
        amount: ApprovalAmount? = nil,
        actionClass: ActionClass,
        sha256: String,
        epoch: Int,
        botName: String,
        createdAt: Date
    ) {
        self.tool = tool
        self.target = target
        self.amount = amount
        self.actionClass = actionClass
        self.sha256 = sha256
        self.epoch = epoch
        self.botName = botName
        self.createdAt = createdAt
    }
}

/// Server-authored preview of an external message/post awaiting owner confirmation (`CH-6`).
public struct OutboundSendPreview: Codable, Sendable, Equatable, Hashable {
    public let connectorId: String
    public let kind: String
    public let accountLabel: String
    public let recipientsOrTarget: [String]
    public let subject: String?
    public let bodyPreview: String
    public let attachmentCount: Int
    public let attachmentSha256s: [String]
    public let threadId: String?
    public let payloadSha256: String
    public let wireJson: String?

    public init(
        connectorId: String,
        kind: String,
        accountLabel: String,
        recipientsOrTarget: [String],
        subject: String? = nil,
        bodyPreview: String,
        attachmentCount: Int = 0,
        attachmentSha256s: [String] = [],
        threadId: String? = nil,
        payloadSha256: String,
        wireJson: String? = nil
    ) {
        self.connectorId = connectorId
        self.kind = kind
        self.accountLabel = accountLabel
        self.recipientsOrTarget = recipientsOrTarget
        self.subject = subject
        self.bodyPreview = bodyPreview
        self.attachmentCount = attachmentCount
        self.attachmentSha256s = attachmentSha256s
        self.threadId = threadId
        self.payloadSha256 = payloadSha256
        self.wireJson = wireJson
    }

    public var kindDisplayLabelKo: String {
        UserFacingCopy.channelName(kind)
    }

    public var formattedRecipientsTarget: String {
        "[\(kindDisplayLabelKo)] \(recipientsOrTarget.joined(separator: ", "))"
    }

    public var formattedAttachmentsKo: String {
        if attachmentSha256s.isEmpty {
            return "\(attachmentCount)건"
        }
        let prefixes = attachmentSha256s.map { String($0.prefix(8)) }.joined(separator: ", ")
        return "\(attachmentCount)건 (\(prefixes))"
    }
}

public struct SkillScriptFile: Codable, Sendable, Equatable, Hashable {
    public let relPath: String
    public let sha256: String
    public let bytes: Int64

    public init(relPath: String, sha256: String, bytes: Int64) {
        self.relPath = relPath
        self.sha256 = sha256
        self.bytes = bytes
    }

    public var formattedBytes: String {
        ByteCountFormatter.string(fromByteCount: max(0, bytes), countStyle: .file)
    }
}

public struct SkillScriptApproval: Codable, Sendable, Equatable, Hashable {
    public let skillId: String
    public let skillName: String
    public let treeSha256: String
    public let files: [SkillScriptFile]
    public let keptUntil: String?

    public init(
        skillId: String,
        skillName: String,
        treeSha256: String,
        files: [SkillScriptFile],
        keptUntil: String? = nil
    ) {
        self.skillId = skillId
        self.skillName = skillName
        self.treeSha256 = treeSha256
        self.files = files
        self.keptUntil = keptUntil
    }
}

public struct ApprovalRequest: Identifiable, Codable, Sendable, Equatable, Hashable {
    public static func sessionToolId(_ approvalId: String) -> String {
        "tool-approval:\(approvalId)"
    }

    public let id: String
    public let cardId: String?
    public let source: ApprovalSource
    public let sessionTool: SessionToolBinding?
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
    /// Nil for a Desk inbox request and for cards the server recorded no summary for.
    public let summary: ApprovalSummary?
    /// Structured external send details authored by the server when confirming an outbound message.
    public let sendPreview: OutboundSendPreview?
    public let skillScript: SkillScriptApproval?
    public let runAction: RunActionTarget?
    public let needsRunScreen: Bool
    public let awaitingSend: Bool
    public let inboxSessionId: String?
    public let inboxRequestId: String?
    public let inboxKind: String?
    public let securityWarning: String?
    public let isPlanApproval: Bool
    public let isEmptyPlanApproval: Bool
    public let turnHasNonEmptyPlan: Bool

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
        summary: ApprovalSummary? = nil,
        sendPreview: OutboundSendPreview? = nil,
        skillScript: SkillScriptApproval? = nil,
        sessionTool: SessionToolBinding? = nil,
        runAction: RunActionTarget? = nil,
        needsRunScreen: Bool = false,
        awaitingSend: Bool = false,
        inboxSessionId: String? = nil,
        inboxRequestId: String? = nil,
        inboxKind: String? = nil,
        securityWarning: String? = nil,
        isPlanApproval: Bool = false,
        isEmptyPlanApproval: Bool = false,
        turnHasNonEmptyPlan: Bool = true
    ) {
        self.id = id
        self.cardId = cardId
        self.source = source
        self.sessionTool = sessionTool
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
        self.summary = summary
        self.sendPreview = sendPreview
        self.skillScript = skillScript
        self.runAction = runAction
        self.needsRunScreen = needsRunScreen
        self.awaitingSend = awaitingSend
        self.inboxSessionId = inboxSessionId
        self.inboxRequestId = inboxRequestId
        self.inboxKind = inboxKind
        let trimmedWarning = (securityWarning ?? sessionTool?.securityWarning)?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.securityWarning = (trimmedWarning?.isEmpty == false) ? trimmedWarning : nil
        self.isPlanApproval = isPlanApproval || sessionTool?.isPlanApproval == true
        self.isEmptyPlanApproval = isEmptyPlanApproval || sessionTool?.isEmptyPlanApproval == true
        self.turnHasNonEmptyPlan = turnHasNonEmptyPlan && (sessionTool?.turnHasNonEmptyPlan ?? true)
    }

    public var isPlanApprovalBlockedByEmptyBody: Bool {
        isPlanApproval && (isEmptyPlanApproval || !turnHasNonEmptyPlan)
    }

    /// The text iOS shows in the Face ID sheet. With a recorded amount it names the amount.
    public func biometricReason(for decision: ApprovalResolution) -> String {
        if let script = skillScript {
            return decision == .deny
                ? "\(script.skillName) 스킬 스크립트 거절을 보냅니다"
                : "\(script.skillName) 스킬 스크립트를 승인하고 씁니다"
        }
        if decision == .deny {
            return "\(authorityTool) → \(authorityTarget) 거절을 보냅니다"
        }
        if let amount = summary?.amount {
            return "\(amount.display) 결제를 승인합니다"
        }
        return "\(authorityTool) → \(authorityTarget) 승인"
    }

    public var requiresBiometric: Bool {
        if source == .stoppedRun { return false }
        if let sessionTool {
            return sessionTool.mayApprove && sessionTool.host.scope == .standard
        }
        return actionClass.requiresBiometricOnMobile || !reversible
    }

    public var orderedActionButtons: [ApprovalResolution] {
        if source == .stoppedRun { return [.deny] }
        if source == .sessionTool {
            guard let sessionTool, sessionTool.host.scope == .standard else { return [] }
            return (sessionTool.mayApprove && !isPlanApprovalBlockedByEmptyBody) ? [.deny, .approve] : [.deny]
        }
        return isPlanApprovalBlockedByEmptyBody ? [.deny] : [.deny, .approve]
    }

    public func isExpired(at now: Date) -> Bool {
        runAction == nil && now >= expiresAt
    }

    public func isIdentical(to other: ApprovalRequest) -> Bool {
        let shown: [KeyPath<ApprovalRequest, String>] = [
            \.id, \.botId, \.botName, \.runId, \.actionId, \.title,
            \.authorityTool, \.authorityTarget, \.botExplanation, \.payloadSha256
        ]
        let bound = [sessionTool?.approvalId, sessionTool?.turnId, securityWarning].map { ($0 ?? "").utf8 }
        let otherBound = [other.sessionTool?.approvalId, other.sessionTool?.turnId, other.securityWarning].map { ($0 ?? "").utf8 }
        return self == other && shown.allSatisfy { self[keyPath: $0].utf8.elementsEqual(other[keyPath: $0].utf8) }
            && zip(bound, otherBound).allSatisfy { $0.elementsEqual($1) }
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
