import Foundation

public enum DomainError: Error, LocalizedError, Sendable, Equatable {
    case noActiveProfile
    case biometricRequired
    case biometricFailed(String)
    case actionForbiddenOnMobile(MobileCapabilityAction)
    case approvalExpired(String)
    case serverRefused(code: String, message: String)
    case networkFailure(String)
    case unauthorized
    case invalidInput(String)

    public var errorDescription: String? {
        switch self {
        case .noActiveProfile:
            return "연결된 Desk 호스트가 없습니다."
        case .biometricRequired:
            return "이 작업은 생체 인증이 필요합니다."
        case .biometricFailed(let reason):
            return reason
        case .actionForbiddenOnMobile(let action):
            return "\(action.rawValue)은(는) 모바일에서 할 수 없습니다."
        case .approvalExpired(let id):
            return "승인 \(id)의 TTL이 지났습니다."
        case .serverRefused(let code, let message):
            return "[\(code)] \(message)"
        case .networkFailure(let message):
            return message
        case .unauthorized:
            return "인증이 필요합니다."
        case .invalidInput(let message):
            return message
        }
    }
}

public protocol BotRepository: Sendable {
    func fetchBots() async throws -> [BotSummary]
    func fetchRooms() async throws -> [RoomSummary]
    func fetchDeliverables(botId: String) async throws -> [DeliverableReceipt]
    func fetchRunDiff(runId: String) async throws -> [DiffFile]
    func sendBotPrompt(botId: String, prompt: String) async throws -> String
}

public protocol InboxRepository: Sendable {
    func fetchPendingApprovals() async throws -> [ApprovalRequest]
    func submitApprovalDecision(
        approval: ApprovalRequest,
        decision: ApprovalResolution,
        biometricAttested: Bool,
        denialReason: String?
    ) async throws -> ApprovalOutcome
}

extension InboxRepository {
    public func submitApprovalDecision(
        approval: ApprovalRequest,
        decision: ApprovalResolution,
        biometricAttested: Bool
    ) async throws -> ApprovalOutcome {
        try await submitApprovalDecision(
            approval: approval,
            decision: decision,
            biometricAttested: biometricAttested,
            denialReason: nil
        )
    }
}

public protocol ProjectRepository: Sendable {
    func fetchProjects() async throws -> [ProjectSummary]
    func fetchIssues(projectId: String) async throws -> [IssueSummary]
    func sendOrchestratorPrompt(_ prompt: String) async throws -> OrchestratorMessage
}

public protocol EstopRepository: Sendable {
    func fetchEstopState() async throws -> EstopState
    func engageEstop(reason: String) async throws -> EstopState
    func releaseEstop() async throws -> EstopState
}

public protocol BoardRepository: Sendable {
    /// Runs from `GET /api/af/state` and pending bot approvals, mapped to board cards.
    func fetchBoard() async throws -> BoardSnapshot
}

public protocol NotificationRepository: Sendable {
    func fetchNotifications() async throws -> [NotificationItem]
}

public protocol UsageRepository: Sendable {
    func fetchUsage(now: Date) async throws -> UsageOverview
}

public protocol IncidentRepository: Sendable {
    func fetchIncidents() async throws -> IncidentOverview
}

public protocol EvidenceRepository: Sendable {
    func fetchEvidence(project: String, run: String, state: CardState, title: String, pullRequests: [RunPullRequest]) async throws -> RunEvidence
    func performAction(project: String, run: String, action: RunAction) async throws -> ActionResult
}

public protocol DeviceRepository: Sendable {
    func fetchDevices() async throws -> [PairedDevice]
    func revokeDevice(id: String) async throws
}

public protocol ConnectionRepository: Sendable {
    func loadProfiles() async -> [RemoteHostProfile]
    func activeProfile() async -> RemoteHostProfile?
    func saveProfile(_ profile: RemoteHostProfile, bearerToken: String?) async throws
    func selectProfile(id: String) async throws -> RemoteHostProfile
    func deleteProfile(id: String) async throws
    func checkHealth(profile: RemoteHostProfile) async throws -> ServerHealth
    func exchangePairing(
        payload: PairingPayload,
        deviceLabel: String
    ) async throws -> (profile: RemoteHostProfile, bearerToken: String)
    func currentVpnStatus() async -> VpnInterfaceStatus
}

public protocol BiometricAuthenticator: Sendable {
    func authenticate(reason: String) async -> Result<Void, DomainError>
}
