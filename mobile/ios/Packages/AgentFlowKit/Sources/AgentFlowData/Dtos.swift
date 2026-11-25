import AgentFlowDomain
import Foundation

public struct PairExchangeRequestDTO: Encodable, Sendable {
    public let code: String
    public let deviceLabel: String
    public let env: String
}

public struct PairExchangeResponseDTO: Decodable, Sendable {
    public let sessionId: String
    public let sessionToken: String
    public let scope: String
    public let boundHost: String
    public let expiresAt: String
    public let hostId: String
    public let serverVersion: String
}

public struct BotsListResponseDTO: Decodable, Sendable {
    public struct BotItemDTO: Decodable, Sendable {
        public let botId: String
        public let slug: String
        public let displayName: String
        public let role: String?
        public let state: String?
        public let autonomyLevel: Int?
        public let policyEpoch: Int?
        public let pendingApprovals: Int?
        public let activeRunId: String?
    }
    public let bots: [BotItemDTO]
}

public struct ApprovalsListResponseDTO: Decodable, Sendable {
    public struct ApprovalItemDTO: Decodable, Sendable {
        public let approvalId: String
        public let botId: String
        public let botName: String?
        public let runId: String
        public let actionId: String?
        public let actionClass: String
        public let title: String?
        public let tool: String?
        public let target: String?
        public let payloadSha256: String?
        public let explanation: String?
        public let reversible: Bool?
        public let tainted: Bool?
        public let policyEpoch: Int?
        public let createdAt: String?
        public let expiresAt: String?
    }
    public let approvals: [ApprovalItemDTO]
}

public struct ApprovalDecisionRequestDTO: Encodable, Sendable {
    public let decision: String
    public let biometricAttested: Bool
}

public struct ApprovalDecisionResponseDTO: Decodable, Sendable {
    public let ok: Bool?
    public let status: String?
    public let code: String?
    public let message: String?
}

public struct EstopResponseDTO: Decodable, Sendable {
    public let estop: Bool?
    public let active: Bool?
    public let estopEpoch: Int?
    public let reason: String?

    public var isEstopActive: Bool {
        estop ?? active ?? false
    }
}

public struct EstopEngageRequestDTO: Encodable, Sendable {
    public let active: Bool
    public let reason: String
}

public struct EstopReleaseRequestDTO: Encodable, Sendable {
    public let active: Bool
    public let confirmationToken: String
}

public struct SnapshotResponseDTO: Decodable, Sendable {
    public struct ProjectDTO: Decodable, Sendable {
        public let id: String
        public let name: String
        public let path: String
    }
    public let projects: [ProjectDTO]?
}

public struct OrchestratorPromptRequestDTO: Encodable, Sendable {
    public let text: String
}

public struct OrchestratorPromptResponseDTO: Decodable, Sendable {
    public let id: String?
    public let text: String?
}

public struct BotRunPromptRequestDTO: Encodable, Sendable {
    public let prompt: String
}

public struct BotRunPromptResponseDTO: Decodable, Sendable {
    public let runId: String?
}

enum DtoMapper {
    static func mapBot(_ dto: BotsListResponseDTO.BotItemDTO) -> BotSummary {
        let rawState = (dto.state ?? "IDLE").uppercased()
        let characterState = BotCharacterState(rawValue: rawState) ?? (rawState == "RUNNING" ? .working : .idle)
        let cardState = CardState(rawValue: rawState) ?? (rawState == "RUNNING" ? .working : .idle)
        return BotSummary(
            id: dto.botId,
            slug: dto.slug,
            displayName: dto.displayName,
            role: dto.role ?? "general",
            state: characterState,
            cardState: cardState,
            autonomyLevel: dto.autonomyLevel ?? 1,
            policyEpoch: dto.policyEpoch ?? 1,
            pendingApprovals: dto.pendingApprovals ?? 0,
            activeRunId: dto.activeRunId
        )
    }

    static func mapApproval(_ dto: ApprovalsListResponseDTO.ApprovalItemDTO) -> ApprovalRequest {
        let iso = ISO8601DateFormatter()
        let createdAt = dto.createdAt.flatMap { iso.date(from: $0) } ?? Date()
        let expiresAt = dto.expiresAt.flatMap { iso.date(from: $0) } ?? createdAt.addingTimeInterval(300)
        let actionClass = ActionClass(rawValue: dto.actionClass) ?? .writeExternal
        return ApprovalRequest(
            id: dto.approvalId,
            botId: dto.botId,
            botName: dto.botName ?? dto.botId,
            runId: dto.runId,
            actionId: dto.actionId ?? dto.approvalId,
            actionClass: actionClass,
            title: dto.title ?? "Approve \(actionClass.rawValue)",
            authorityTool: dto.tool ?? actionClass.rawValue,
            authorityTarget: dto.target ?? dto.runId,
            payloadSha256: dto.payloadSha256 ?? "unverified",
            botExplanation: dto.explanation ?? "Pending human review.",
            reversible: dto.reversible ?? false,
            tainted: dto.tainted ?? false,
            policyEpoch: dto.policyEpoch ?? 1,
            createdAt: createdAt,
            expiresAt: expiresAt,
            narrowerOptionLabel: actionClass == .send || actionClass == .writeExternal
                ? "Allow once (narrow scope)"
                : nil
        )
    }
}
