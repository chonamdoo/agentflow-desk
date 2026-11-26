import AgentFlowAGUI
import AgentFlowDomain
import Foundation

public struct FlexibleTimestamp: Decodable, Sendable {
    public let date: Date?

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if let millis = try? container.decode(Double.self) {
            self.date = Date(timeIntervalSince1970: millis / 1000.0)
            return
        }
        if let text = try? container.decode(String.self) {
            let iso = ISO8601DateFormatter()
            iso.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
            if let parsed = iso.date(from: text) {
                self.date = parsed
                return
            }
            let basicIso = ISO8601DateFormatter()
            self.date = basicIso.date(from: text)
            return
        }
        self.date = nil
    }
}

public struct PairExchangeRequestDTO: Encodable, Sendable {
    public let code: String
    public let deviceLabel: String
    public let env: String
    /// Base64 X.509 SPKI of this phone's biometric key; omitted when no key exists yet.
    public let biometricPublicKey: String?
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

public struct BotDetailResponseDTO: Decodable, Sendable {
    public struct DeliverableDTO: Decodable, Sendable {
        public let deliverableId: String
        public let runId: String
        public let type: String
        public let artifactSha256: String
        public let sealedSha256: String?
        public let sealedAt: FlexibleTimestamp?
    }

    public struct VerifiedScopeEntryDTO: Decodable, Sendable {
        public let check: String
        public let gitSha: String?
        public let environment: String?
        public let result: String?
    }

    public struct UnverifiedScopeEntryDTO: Decodable, Sendable {
        public let check: String
        public let reason: String?
    }

    public struct ReviewReceiptDTO: Decodable, Sendable {
        public let verifiedScope: [VerifiedScopeEntryDTO]?
        public let unverifiedScope: [UnverifiedScopeEntryDTO]?
    }

    public let deliverables: [DeliverableDTO]?
    public let reviewReceipt: ReviewReceiptDTO?
}

public struct ApprovalSummaryDTO: Decodable, Sendable {
    public struct AmountDTO: Decodable, Sendable {
        public let minor: Int
        public let currency: String
        public let display: String
    }

    public let tool: String?
    public let target: String?
    public let amount: AmountDTO?
    public let actionClass: String?
    public let sha256: String?
    public let epoch: Int?
    public let botName: String?
    public let createdAt: FlexibleTimestamp?
}

public struct ApprovalsListResponseDTO: Decodable, Sendable {
    public struct ApprovalItemDTO: Decodable, Sendable {
        public let approvalId: String
        public let cardId: String?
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
        public let createdAt: FlexibleTimestamp?
        public let expiresAt: FlexibleTimestamp?
        public let summary: ApprovalSummaryDTO?
    }

    public struct NeedsYouCardDTO: Decodable, Sendable {
        public struct DescriptorDTO: Decodable, Sendable {
            public let tool: String?
            public let actionClass: String?
            public let target: String?
        }
        public let cardId: String
        public let approvalId: String
        public let descriptor: DescriptorDTO?
        public let summary: ApprovalSummaryDTO?
    }

    public let approvals: [ApprovalItemDTO]
    public let cards: [NeedsYouCardDTO]?
}

public struct IssueTicketRequestDTO: Encodable, Sendable {
    public let approvalId: String
    public let cardId: String?
    public let action: String
    public let payloadSha256: String
    public let policyEpoch: Int
    public let biometricVerified: Bool

    public init(
        approvalId: String,
        cardId: String?,
        action: String,
        payloadSha256: String,
        policyEpoch: Int,
        biometricVerified: Bool
    ) {
        self.approvalId = approvalId
        self.cardId = cardId
        self.action = action
        self.payloadSha256 = payloadSha256
        self.policyEpoch = policyEpoch
        self.biometricVerified = biometricVerified
    }
}

public struct IssueTicketResponseDTO: Decodable, Sendable {
    public let ticket: JsonValue
}

public struct DispatchTicketRequestDTO: Encodable, Sendable {
    public let kind: String
    public let ticket: JsonValue
    /// Owner's denial note; the server only honours it for a `deny` ticket.
    public let reason: String?
    public let biometricChallengeId: String?
    /// Base64 DER ECDSA signature over the challenge's `signingPayload`, made by the hardware key.
    public let biometricSignature: String?

    public init(
        kind: String,
        ticket: JsonValue,
        reason: String? = nil,
        biometricChallengeId: String? = nil,
        biometricSignature: String? = nil
    ) {
        self.kind = kind
        self.ticket = ticket
        self.reason = reason
        self.biometricChallengeId = biometricChallengeId
        self.biometricSignature = biometricSignature
    }
}

public struct BiometricChallengeRequestDTO: Encodable, Sendable {
    public let ticketId: String
}

public struct BiometricChallengeResponseDTO: Decodable, Sendable {
    public let biometricChallengeId: String
    public let signingPayload: String
}

/// The 200 body of biometric-key registration; its content is not used.
public struct BiometricKeyResponseDTO: Decodable, Sendable {}

public struct BiometricKeyRequestDTO: Encodable, Sendable {
    public let publicKey: String
}

public struct GenUiSubmitRequestDTO: Encodable, Sendable {
    public let values: [String: String]
}

public struct GenUiSubmitResponseDTO: Decodable, Sendable {
    public let blockId: String
    public let approvalId: String
    public let cardId: String?
}

public struct MobileDevicesDTO: Decodable, Sendable {
    public struct Device: Decodable, Sendable {
        public let id: String
        public let label: String
        public let scope: String?
        public let lastSeenAt: FlexibleTimestamp?
        public let isCurrent: Bool
        public let biometricKeyRegistered: Bool?

        enum CodingKeys: String, CodingKey {
            case id, label, scope, biometricKeyRegistered
            case lastSeenAt = "last_seen_at"
            case isCurrent = "is_current"
        }
    }

    public struct Push: Decodable, Sendable {
        public let apns: Bool
        public let fcm: Bool
    }

    public let devices: [Device]
    public let push: Push?
}

public struct PushTokenRequestDTO: Encodable, Sendable {
    public let platform: String
    public let token: String
}

public struct PushTokenResponseDTO: Decodable, Sendable {
    public let registered: Bool
}

public struct HostEnvironmentDTO: Decodable, Sendable {
    public let environmentId: String?
    public let serverVersion: String?
    public let afVersion: String?
}

public struct DispatchTicketResponseDTO: Decodable, Sendable {
    public let dispatched: Bool
    public let kind: String?
    public let ticketId: String?
    public let cardId: String?
    public let approvalId: String?
    public let action: String?
    public let domainEffect: String?
    /// True when the denial note was stored as a rework instruction for the bot run.
    public let reworkInstructionRecorded: Bool?
}

public struct InboxItemDTO: Decodable, Sendable {
    public let id: String
    public let kind: String
    public let status: String
    public let title: String
    public let body: String?
    public let projectId: String?
    public let sessionId: String?
    public let requestId: String?
    public let createdAt: FlexibleTimestamp?
}

public struct RuntimeApprovalResponseDTO: Encodable, Sendable {
    public let kind: String
    public let decision: String
    public let decidedBy: String
    /// Forwarded to the agent with a denial (`RuntimeResponse.message`); nil omits the key.
    public let message: String?
}

public struct ResolveInboxRequestDTO: Encodable, Sendable {
    public let response: RuntimeApprovalResponseDTO
    public let status: String
}

public struct ResolveInboxResponseDTO: Decodable, Sendable {
    public let id: String?
    public let status: String?
}

public struct SessionDiffScopeRequestDTO: Encodable, Sendable {
    public let kind: String
}

public struct SessionDiffResponseDTO: Decodable, Sendable {
    public struct FileDTO: Decodable, Sendable {
        public let path: String
        public let additions: Int
        public let deletions: Int
        public let patch: String?
    }
    public let files: [FileDTO]
}

public struct GithubIssuesResponseDTO: Decodable, Sendable {
    public struct IssueDTO: Decodable, Sendable {
        public let projectId: String
        public let number: Int
        public let title: String
        public let state: String
        public let author: String?
        public let sessionIds: [String]?
    }
    public let issues: [IssueDTO]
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
    public let reason: String?
    public let biometricChallengeId: String
    public let biometricSignature: String
}

public struct SnapshotResponseDTO: Decodable, Sendable {
    public struct ProjectDTO: Decodable, Sendable {
        public let id: String
        public let name: String
        public let path: String
    }
    public let projects: [ProjectDTO]?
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

    static func mapApproval(
        _ dto: ApprovalsListResponseDTO.ApprovalItemDTO,
        card: ApprovalsListResponseDTO.NeedsYouCardDTO? = nil
    ) -> ApprovalRequest {
        let createdAt = dto.createdAt?.date ?? Date()
        let expiresAt = dto.expiresAt?.date ?? createdAt.addingTimeInterval(300)
        let actionClass = ActionClass(rawValue: dto.actionClass) ?? .writeExternal
        return ApprovalRequest(
            id: dto.approvalId,
            cardId: dto.cardId ?? card?.cardId,
            source: .botApproval,
            botId: dto.botId,
            botName: dto.botName ?? dto.botId,
            runId: dto.runId,
            actionId: dto.actionId ?? dto.approvalId,
            actionClass: actionClass,
            title: dto.title ?? "Approve \(actionClass.rawValue)",
            authorityTool: dto.tool ?? dto.summary?.tool ?? card?.descriptor?.tool ?? card?.summary?.tool ?? actionClass.rawValue,
            authorityTarget: dto.target ?? dto.summary?.target ?? card?.descriptor?.target ?? card?.summary?.target ?? dto.runId,
            payloadSha256: dto.payloadSha256 ?? "unverified",
            botExplanation: dto.explanation ?? "Pending human review.",
            reversible: dto.reversible ?? false,
            tainted: dto.tainted ?? false,
            policyEpoch: dto.policyEpoch ?? 1,
            createdAt: createdAt,
            expiresAt: expiresAt,
            summary: mapSummary(dto.summary ?? card?.summary)
        )
    }

    /// A summary the server sent incompletely is dropped, not completed with guesses.
    static func mapSummary(_ dto: ApprovalSummaryDTO?) -> ApprovalSummary? {
        guard let dto,
              let rawClass = dto.actionClass, let actionClass = ActionClass(rawValue: rawClass),
              let sha = dto.sha256, let epoch = dto.epoch,
              let botName = dto.botName, let createdAt = dto.createdAt?.date else { return nil }
        return ApprovalSummary(
            tool: dto.tool,
            target: dto.target,
            amount: dto.amount.map { ApprovalAmount(minor: $0.minor, currency: $0.currency, display: $0.display) },
            actionClass: actionClass,
            sha256: sha,
            epoch: epoch,
            botName: botName,
            createdAt: createdAt
        )
    }

    static func mapInboxApproval(_ dto: InboxItemDTO) -> ApprovalRequest {
        let createdAt = dto.createdAt?.date ?? Date()
        return ApprovalRequest(
            id: dto.id,
            cardId: nil,
            source: .decisionInbox,
            botId: dto.projectId ?? "desk",
            botName: "Desk Inbox",
            runId: dto.sessionId ?? dto.id,
            actionId: dto.requestId ?? dto.id,
            actionClass: .writeLocal,
            title: dto.title,
            authorityTool: "inbox.approval",
            authorityTarget: dto.sessionId ?? dto.projectId ?? dto.id,
            payloadSha256: dto.requestId ?? dto.id,
            botExplanation: dto.body ?? dto.title,
            reversible: true,
            tainted: false,
            policyEpoch: 1,
            createdAt: createdAt,
            expiresAt: createdAt.addingTimeInterval(3600)
        )
    }

    static func mapDeliverables(_ dto: BotDetailResponseDTO) -> [DeliverableReceipt] {
        let verifiedEntries = dto.reviewReceipt?.verifiedScope ?? []
        let unverifiedEntries = dto.reviewReceipt?.unverifiedScope ?? []

        return (dto.deliverables ?? []).map { item in
            let deliverableCheck = "deliverable:\(item.deliverableId)"
            let matchingGitSha = verifiedEntries.first {
                $0.check == deliverableCheck
            }?.gitSha
            let verifiedChecks = verifiedEntries
                .filter { !$0.check.hasPrefix("deliverable:") || $0.check == deliverableCheck }
                .map { entry in
                    if let result = entry.result {
                        return "\(entry.check): \(result)"
                    }
                    return entry.check
                }
            let unverifiedChecks = unverifiedEntries
                .filter { !$0.check.hasPrefix("deliverable:") || $0.check == deliverableCheck }
                .map { entry in
                    if let reason = entry.reason {
                        return "\(entry.check): \(reason)"
                    }
                    return entry.check
                }

            return DeliverableReceipt(
                id: item.deliverableId,
                runId: item.runId,
                type: item.type,
                artifactSha256: item.artifactSha256,
                sealedSha256: item.sealedSha256,
                gitSha: matchingGitSha,
                verifiedChecks: verifiedChecks,
                unverifiedChecks: unverifiedChecks,
                sealedAt: item.sealedAt?.date
            )
        }
    }

    static func mapDiffFiles(_ dto: SessionDiffResponseDTO) -> [DiffFile] {
        dto.files.map { file in
            DiffFile(
                path: file.path,
                additions: file.additions,
                deletions: file.deletions,
                lines: parseUnifiedPatch(file.patch ?? "", path: file.path)
            )
        }
    }

    static func mapIssues(_ dto: GithubIssuesResponseDTO) -> [IssueSummary] {
        dto.issues.map { item in
            let state: CardState
            if item.state.lowercased() == "closed" {
                state = .merged
            } else if let sessions = item.sessionIds, !sessions.isEmpty {
                state = .working
            } else {
                state = .idle
            }
            return IssueSummary(
                id: "\(item.projectId)#\(item.number)",
                projectId: item.projectId,
                number: item.number,
                title: item.title,
                cardState: state,
                assignee: item.author
            )
        }
    }

    static func parseUnifiedPatch(_ patch: String, path: String) -> [DiffHunkLine] {
        guard !patch.isEmpty else { return [] }
        var lines: [DiffHunkLine] = []
        var oldLine = 0
        var newLine = 0
        var lineIndex = 0

        for rawLine in patch.split(separator: "\n", omittingEmptySubsequences: false) {
            let line = String(rawLine)
            if line.hasPrefix("diff --git") || line.hasPrefix("index ")
                || line.hasPrefix("--- ") || line.hasPrefix("+++ ") {
                continue
            }
            if line.hasPrefix("@@ ") {
                if let parsed = parseHunkHeader(line) {
                    oldLine = parsed.oldStart
                    newLine = parsed.newStart
                }
                continue
            }
            lineIndex += 1
            if line.hasPrefix("+") {
                lines.append(
                    DiffHunkLine(
                        id: "\(path):\(lineIndex)",
                        oldLine: nil,
                        newLine: newLine,
                        kind: .addition,
                        text: String(line.dropFirst())
                    )
                )
                newLine += 1
            } else if line.hasPrefix("-") {
                lines.append(
                    DiffHunkLine(
                        id: "\(path):\(lineIndex)",
                        oldLine: oldLine,
                        newLine: nil,
                        kind: .deletion,
                        text: String(line.dropFirst())
                    )
                )
                oldLine += 1
            } else {
                let text = line.hasPrefix(" ") ? String(line.dropFirst()) : line
                lines.append(
                    DiffHunkLine(
                        id: "\(path):\(lineIndex)",
                        oldLine: oldLine,
                        newLine: newLine,
                        kind: .context,
                        text: text
                    )
                )
                oldLine += 1
                newLine += 1
            }
        }
        return lines
    }

    private static func parseHunkHeader(_ header: String) -> (oldStart: Int, newStart: Int)? {
        let parts = header.split(separator: " ")
        guard parts.count >= 3,
              parts[1].hasPrefix("-"),
              parts[2].hasPrefix("+") else {
            return nil
        }
        let oldToken = parts[1].dropFirst().split(separator: ",").first.flatMap { Int($0) }
        let newToken = parts[2].dropFirst().split(separator: ",").first.flatMap { Int($0) }
        guard let oldStart = oldToken, let newStart = newToken else {
            return nil
        }
        return (oldStart, newStart)
    }
}

public struct McpInstallItemDTO: Decodable, Sendable {
    public let installId: String
    public let titleKo: String?
    public let name: String?
    public let transport: String?
    public let riskTier: String?
    public let pinnedVersion: String?
    public let enabled: Bool?
    public let targetBotIds: [String]?
    public let lastTestOk: Bool?
    public let lastToolCount: Int?
}

public struct McpInstallsResponseDTO: Decodable, Sendable {
    public let installs: [McpInstallItemDTO]
}

public struct McpInstallEnvelopeDTO: Decodable, Sendable {
    public let install: McpInstallItemDTO
}

public struct McpInstallToggleRequestDTO: Encodable, Sendable {
    public let enabled: Bool
    public let botId: String
}

extension DtoMapper {
    static func mapMcpInstall(_ dto: McpInstallItemDTO) -> McpInstallSummary {
        McpInstallSummary(
            installId: dto.installId,
            titleKo: dto.titleKo ?? dto.name ?? dto.installId,
            transport: dto.transport ?? "stdio",
            riskTier: dto.riskTier ?? "read_only",
            pinnedVersion: dto.pinnedVersion ?? "",
            enabled: dto.enabled ?? false,
            targetBotIds: dto.targetBotIds ?? [],
            lastTestOk: dto.lastTestOk,
            lastToolCount: dto.lastToolCount
        )
    }
}
