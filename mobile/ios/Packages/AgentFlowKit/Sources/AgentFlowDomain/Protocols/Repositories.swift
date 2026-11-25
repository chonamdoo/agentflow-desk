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
            return "No active Desk host profile is selected."
        case .biometricRequired:
            return "Biometric verification is required for this action."
        case .biometricFailed(let reason):
            return reason
        case .actionForbiddenOnMobile(let action):
            return "Action \(action.rawValue) is not permitted on mobile."
        case .approvalExpired(let id):
            return "Approval \(id) has expired."
        case .serverRefused(let code, let message):
            return "[\(code)] \(message)"
        case .networkFailure(let message):
            return message
        case .unauthorized:
            return "Authentication required."
        case .invalidInput(let message):
            return message
        }
    }
}

public protocol BotRepository: Sendable {
    func fetchBots() async throws -> [BotSummary]
    func fetchDeliverables(botId: String) async throws -> [DeliverableReceipt]
    func fetchRunDiff(runId: String) async throws -> [DiffFile]
    func sendBotPrompt(botId: String, prompt: String) async throws -> String
}

public protocol InboxRepository: Sendable {
    func fetchPendingApprovals() async throws -> [ApprovalRequest]
    func submitApprovalDecision(
        approval: ApprovalRequest,
        decision: ApprovalResolution,
        biometricAttested: Bool
    ) async throws -> ApprovalOutcome
}

public protocol ProjectRepository: Sendable {
    func fetchProjects() async throws -> [ProjectSummary]
    func fetchIssues(projectId: String) async throws -> [IssueSummary]
    func sendOrchestratorPrompt(_ prompt: String) async throws -> OrchestratorMessage
}

public protocol EstopRepository: Sendable {
    func fetchEstopState() async throws -> EstopState
    func engageEstop(reason: String) async throws -> EstopState
    func releaseEstop(confirmationToken: String) async throws -> EstopState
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
