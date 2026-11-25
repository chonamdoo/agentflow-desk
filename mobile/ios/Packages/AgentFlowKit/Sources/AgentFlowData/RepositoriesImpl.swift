import AgentFlowAGUI
import AgentFlowDomain
import Factory
import Foundation

public actor RemoteProfileStore: ConnectionRepository {
    private let defaultsKey = "agentflow.remote.profiles.v1"
    private let activeKey = "agentflow.remote.activeProfileId.v1"
    private let tokenStore: any SecureTokenStore
    private let apiClient: AgentFlowAPIClient
    private let vpnMonitor: TailscaleNetworkMonitor
    private var profiles: [RemoteHostProfile]
    private var activeId: String?

    public init(
        tokenStore: any SecureTokenStore = KeychainTokenStore(),
        apiClient: AgentFlowAPIClient = AgentFlowAPIClient(),
        vpnMonitor: TailscaleNetworkMonitor = TailscaleNetworkMonitor()
    ) {
        self.tokenStore = tokenStore
        self.apiClient = apiClient
        self.vpnMonitor = vpnMonitor
        if let data = UserDefaults.standard.data(forKey: defaultsKey),
           let decoded = try? JSONDecoder().decode([RemoteHostProfile].self, from: data) {
            self.profiles = decoded
        } else {
            self.profiles = []
        }
        self.activeId = UserDefaults.standard.string(forKey: activeKey)
    }

    public func loadProfiles() async -> [RemoteHostProfile] {
        profiles
    }

    public func activeProfile() async -> RemoteHostProfile? {
        if let activeId, let match = profiles.first(where: { $0.id == activeId }) {
            return match
        }
        return profiles.first
    }

    public func bearerToken(for profileId: String) -> String? {
        tokenStore.loadToken(forKey: "token.\(profileId)")
    }

    public func saveProfile(_ profile: RemoteHostProfile, bearerToken: String?) async throws {
        if let idx = profiles.firstIndex(where: { $0.id == profile.id }) {
            profiles[idx] = profile
        } else {
            profiles.insert(profile, at: 0)
        }
        if activeId == nil {
            activeId = profile.id
        }
        persist()
        if let bearerToken, !bearerToken.isEmpty {
            try tokenStore.saveToken(bearerToken, forKey: "token.\(profile.id)")
        }
    }

    public func selectProfile(id: String) async throws -> RemoteHostProfile {
        guard let profile = profiles.first(where: { $0.id == id }) else {
            throw DomainError.noActiveProfile
        }
        activeId = profile.id
        persist()
        return profile
    }

    public func deleteProfile(id: String) async throws {
        profiles.removeAll { $0.id == id }
        tokenStore.deleteToken(forKey: "token.\(id)")
        if activeId == id {
            activeId = profiles.first?.id
        }
        persist()
    }

    public func checkHealth(profile: RemoteHostProfile) async throws -> ServerHealth {
        let token = bearerToken(for: profile.id)
        return try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/health",
            bearerToken: token
        )
    }

    public func exchangePairing(
        payload: PairingPayload,
        deviceLabel: String
    ) async throws -> (profile: RemoteHostProfile, bearerToken: String) {
        guard let code = payload.pairingCode else {
            throw DomainError.invalidInput("Pairing code is missing.")
        }
        let body = PairExchangeRequestDTO(
            code: code,
            deviceLabel: deviceLabel,
            env: payload.environmentId ?? "default"
        )
        let response: PairExchangeResponseDTO = try await apiClient.post(
            baseURL: payload.primaryURL,
            path: "/api/auth/pair/exchange",
            body: body
        )
        let resolvedScope = MobileScope(rawValue: response.scope) ?? payload.scope
        let profile = RemoteHostProfile(
            id: response.hostId,
            label: response.boundHost,
            baseURL: payload.primaryURL,
            tailscaleHost: payload.tailscaleHost ?? response.boundHost,
            lanHost: payload.lanHost,
            environmentId: response.hostId,
            scope: resolvedScope,
            agUiStreamTemplate: payload.agUiStreamTemplate,
            lastVerifiedVersion: response.serverVersion,
            lastCheckedAt: Date()
        )
        return (profile, response.sessionToken)
    }

    public func currentVpnStatus() async -> VpnInterfaceStatus {
        await vpnMonitor.currentStatus()
    }

    private func persist() {
        if let encoded = try? JSONEncoder().encode(profiles) {
            UserDefaults.standard.set(encoded, forKey: defaultsKey)
        }
        UserDefaults.standard.set(activeId, forKey: activeKey)
    }
}

public final class LiveAgentFlowRepository: BotRepository, InboxRepository, ProjectRepository, EstopRepository, Sendable {
    private let apiClient: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore

    public init(apiClient: AgentFlowAPIClient, profileStore: RemoteProfileStore) {
        self.apiClient = apiClient
        self.profileStore = profileStore
    }

    private func activeContext() async throws -> (profile: RemoteHostProfile, token: String?) {
        guard let profile = await profileStore.activeProfile() else {
            throw DomainError.noActiveProfile
        }
        let token = await profileStore.bearerToken(for: profile.id)
        return (profile, token)
    }

    public func fetchBots() async throws -> [BotSummary] {
        let (profile, token) = try await activeContext()
        let dto: BotsListResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots",
            bearerToken: token
        )
        return dto.bots.map(DtoMapper.mapBot)
    }

    public func fetchDeliverables(botId: String) async throws -> [DeliverableReceipt] {
        _ = try await activeContext()
        return []
    }

    public func fetchRunDiff(runId: String) async throws -> [DiffFile] {
        _ = try await activeContext()
        return []
    }

    public func sendBotPrompt(botId: String, prompt: String) async throws -> String {
        let (profile, token) = try await activeContext()
        let response: BotRunPromptResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/\(botId)/runs",
            body: BotRunPromptRequestDTO(prompt: prompt),
            bearerToken: token
        )
        return response.runId ?? UUID().uuidString
    }

    public func fetchPendingApprovals() async throws -> [ApprovalRequest] {
        let (profile, token) = try await activeContext()
        let dto: ApprovalsListResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots/approvals",
            bearerToken: token
        )
        return dto.approvals.map(DtoMapper.mapApproval)
    }

    public func submitApprovalDecision(
        approvalId: String,
        decision: ApprovalResolution,
        biometricAttested: Bool
    ) async throws -> ApprovalOutcome {
        let (profile, token) = try await activeContext()
        let response: ApprovalDecisionResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/inbox/\(approvalId)/resolve",
            body: ApprovalDecisionRequestDTO(
                decision: decision.rawValue,
                biometricAttested: biometricAttested
            ),
            bearerToken: token
        )
        return ApprovalOutcome(
            approvalId: approvalId,
            decision: decision,
            acceptedByServer: response.ok ?? true,
            refusalCode: response.code,
            message: response.message ?? "Submitted to Desk; awaiting next authoritative snapshot."
        )
    }

    public func fetchProjects() async throws -> [ProjectSummary] {
        let (profile, token) = try await activeContext()
        let snapshot: SnapshotResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/snapshot",
            bearerToken: token
        )
        return (snapshot.projects ?? []).map {
            ProjectSummary(
                id: $0.id,
                name: $0.name,
                path: $0.path,
                activeSessions: 0,
                needsYouCount: 0,
                cardState: .idle
            )
        }
    }

    public func fetchIssues(projectId: String) async throws -> [IssueSummary] {
        _ = try await activeContext()
        return []
    }

    public func sendOrchestratorPrompt(_ prompt: String) async throws -> OrchestratorMessage {
        let (profile, token) = try await activeContext()
        let response: OrchestratorPromptResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/orchestration/orchestrator/messages",
            body: OrchestratorPromptRequestDTO(text: prompt),
            bearerToken: token
        )
        return OrchestratorMessage(
            id: response.id ?? UUID().uuidString,
            role: .orchestrator,
            text: response.text ?? "Queued on Desk Orchestrator.",
            timestamp: Date()
        )
    }

    public func fetchEstopState() async throws -> EstopState {
        let (profile, token) = try await activeContext()
        let dto: EstopResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots/status",
            bearerToken: token
        )
        return EstopState(active: dto.isEstopActive, estopEpoch: dto.estopEpoch ?? 0, reason: dto.reason, updatedAt: Date())
    }

    public func engageEstop(reason: String) async throws -> EstopState {
        let (profile, token) = try await activeContext()
        let dto: EstopResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/estop",
            body: EstopEngageRequestDTO(active: true, reason: reason),
            bearerToken: token
        )
        return EstopState(active: dto.isEstopActive, estopEpoch: dto.estopEpoch ?? 1, reason: dto.reason, updatedAt: Date())
    }

    public func releaseEstop(confirmationToken: String) async throws -> EstopState {
        let (profile, token) = try await activeContext()
        let dto: EstopResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/estop",
            body: EstopReleaseRequestDTO(active: false, confirmationToken: confirmationToken),
            bearerToken: token
        )
        return EstopState(active: dto.isEstopActive, estopEpoch: dto.estopEpoch ?? 0, reason: dto.reason, updatedAt: Date())
    }
}

public extension Container {
    var apiClient: Factory<AgentFlowAPIClient> {
        self { AgentFlowAPIClient() }.singleton
    }

    var tokenStore: Factory<any SecureTokenStore> {
        self { KeychainTokenStore() }.singleton
    }

    var tailscaleMonitor: Factory<TailscaleNetworkMonitor> {
        self { TailscaleNetworkMonitor() }.singleton
    }

    var biometricAuthenticator: Factory<any BiometricAuthenticator> {
        self { LocalBiometricAuthenticator() }.singleton
    }

    var remoteProfileStore: Factory<RemoteProfileStore> {
        self {
            RemoteProfileStore(
                tokenStore: self.tokenStore(),
                apiClient: self.apiClient(),
                vpnMonitor: self.tailscaleMonitor()
            )
        }.singleton
    }

    var connectionRepository: Factory<any ConnectionRepository> {
        self { self.remoteProfileStore() }.singleton
    }

    var liveRepository: Factory<LiveAgentFlowRepository> {
        self {
            LiveAgentFlowRepository(
                apiClient: self.apiClient(),
                profileStore: self.remoteProfileStore()
            )
        }.singleton
    }

    var botRepository: Factory<any BotRepository> {
        self { self.liveRepository() }.singleton
    }

    var inboxRepository: Factory<any InboxRepository> {
        self { self.liveRepository() }.singleton
    }

    var projectRepository: Factory<any ProjectRepository> {
        self { self.liveRepository() }.singleton
    }

    var estopRepository: Factory<any EstopRepository> {
        self { self.liveRepository() }.singleton
    }

    var agUiStreamClient: Factory<any AgUiStreamingClient> {
        self { URLSessionAgUiStreamClient() }.singleton
    }
}
