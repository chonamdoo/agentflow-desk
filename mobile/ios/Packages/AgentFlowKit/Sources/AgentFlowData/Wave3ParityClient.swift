import AgentFlowDomain
import Foundation

public protocol Wave3ParityClientProtocol: Sendable {
    func fetchChannelPairings() async throws -> ChannelPairingsOverview
    func fetchImageEngines(projectId: String?) async throws -> ImageEngineOverview
    func fetchUsageSettings() async throws -> UsagePreferences
    func saveUsageSettings(_ payload: UsagePreferencesPayload) async throws -> UsagePreferences
    func fetchSetupStatus(refresh: Bool) async throws -> HostSetupStatus
    func signOut() async throws -> SignOutOutcome
    func archiveSession(id: String) async throws -> SessionArchiveOutcome
    func unarchiveSession(id: String) async throws -> SessionArchiveOutcome
    func listHarnessProgress(projectId: String?, provider: String?) async throws -> HarnessProgressOverview
    func getHarnessProgress(runId: String) async throws -> HarnessRunSummary
}

public final class LiveWave3ParityClient: Wave3ParityClientProtocol, Sendable {
    private let api: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore
    private let boundHost: RemoteHostProfile?

    public init(
        api: AgentFlowAPIClient,
        profileStore: RemoteProfileStore,
        boundHost: RemoteHostProfile? = nil
    ) {
        self.api = api
        self.profileStore = profileStore
        self.boundHost = boundHost
    }

    public func fetchChannelPairings() async throws -> ChannelPairingsOverview {
        try await execute(requireWrite: false) { context in
            let dto: ChannelPairingsDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/channels/pairings",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return Wave3ParityMapper.mapChannelPairings(dto)
        }
    }

    public func fetchChannelTickets() async throws -> [ChannelActionTicketSummary] {
        try await execute(requireWrite: false) { context in
            let dto: ChannelTicketsResponseDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/channels/tickets",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return Wave3ParityMapper.mapChannelTickets(dto)
        }
    }

    public func fetchImageEngines(projectId: String? = nil) async throws -> ImageEngineOverview {
        try await execute(requireWrite: false) { context in
            var query: [URLQueryItem] = []
            if let trimmed = projectId?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty {
                query.append(URLQueryItem(name: "projectId", value: trimmed))
            }
            let dto: ImageEnginesDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/images/engines",
                queryItems: query,
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return Wave3ParityMapper.mapImageEngines(dto)
        }
    }

    public func fetchUsageSettings() async throws -> UsagePreferences {
        try await execute(requireWrite: false) { context in
            let dto: UsageSettingsDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/usage/settings",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return Wave3ParityMapper.mapUsageSettings(dto)
        }
    }

    public func saveUsageSettings(_ payload: UsagePreferencesPayload) async throws -> UsagePreferences {
        try UsageSettingsValidator.validate(payload)
        return try await execute(requireWrite: true) { context in
            let body = UsageSettingsBodyDTO(from: payload)
            let dto: UsageSettingsDTO = try await api.put(
                baseURL: context.profile.baseURL,
                path: "/api/usage/settings",
                body: body,
                bearerToken: context.token
            )
            return Wave3ParityMapper.mapUsageSettings(dto)
        }
    }

    public func fetchSetupStatus(refresh: Bool = false) async throws -> HostSetupStatus {
        try await execute(requireWrite: false) { context in
            let query = refresh ? [URLQueryItem(name: "refresh", value: "true")] : []
            let dto: SetupStatusDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/setup/status",
                queryItems: query,
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return Wave3ParityMapper.mapSetupStatus(dto)
        }
    }

    public func signOut() async throws -> SignOutOutcome {
        try await execute(requireWrite: false) { context in
            let receipt: SignOutReceiptDTO = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/auth/sign-out",
                body: EmptyBody(),
                bearerToken: context.token
            )
            guard receipt.ok else {
                throw DomainError.serverRefused(
                    code: "sign_out_unconfirmed",
                    message: "서버에서 로그아웃 완료를 확인하지 못했습니다."
                )
            }
            api.connectionIdStore.clear(for: context.profile.baseURL)
            return SignOutOutcome(ok: true, hostId: context.profile.id)
        }
    }

    public func archiveSession(id: String) async throws -> SessionArchiveOutcome {
        try await setSessionArchived(id: id, archived: true)
    }

    public func unarchiveSession(id: String) async throws -> SessionArchiveOutcome {
        try await setSessionArchived(id: id, archived: false)
    }

    private func setSessionArchived(id: String, archived: Bool) async throws -> SessionArchiveOutcome {
        guard let encoded = RemoteHostProfile.encodePathSegment(id) else {
            throw DomainError.invalidInput("세션 식별자가 올바르지 않습니다.")
        }
        return try await execute(requireWrite: true) { context in
            let action = archived ? "archive" : "unarchive"
            let receipt: ArchiveReceiptDTO = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encoded)/\(action)",
                body: EmptyBody(),
                bearerToken: context.token
            )
            let outcome = Wave3ParityMapper.mapArchiveReceipt(receipt)
            guard outcome.session.id == id, outcome.session.isArchived == archived else {
                throw DomainError.invalidInput("보관 상태를 확인하지 못했습니다. 새로고침 후 다시 확인하세요.")
            }
            return outcome
        }
    }

    public func listHarnessProgress(
        projectId: String? = nil,
        provider: String? = nil
    ) async throws -> HarnessProgressOverview {
        try await execute(requireWrite: false) { context in
            var query: [URLQueryItem] = []
            if let pid = projectId?.trimmingCharacters(in: .whitespacesAndNewlines), !pid.isEmpty {
                query.append(URLQueryItem(name: "projectId", value: pid))
            }
            if let prov = provider?.trimmingCharacters(in: .whitespacesAndNewlines), !prov.isEmpty {
                query.append(URLQueryItem(name: "provider", value: prov))
            }
            let dto: HarnessProgressDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/harness-progress",
                queryItems: query,
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            guard dto.schema == 1, dto.ok else {
                throw DomainError.invalidInput("실행 진행 응답 형식을 확인하지 못했습니다.")
            }
            return Wave3ParityMapper.mapHarnessProgress(dto)
        }
    }

    public func getHarnessProgress(runId: String) async throws -> HarnessRunSummary {
        guard let encoded = RemoteHostProfile.encodePathSegment(runId) else {
            throw DomainError.invalidInput("실행 식별자가 올바르지 않습니다.")
        }
        return try await execute(requireWrite: false) { context in
            let dto: HarnessRunDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/harness-progress/\(encoded)",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            guard dto.schema == 1, dto.runId == runId else {
                throw DomainError.invalidInput("실행 진행 상세 응답을 확인하지 못했습니다.")
            }
            return Wave3ParityMapper.mapHarnessRun(dto)
        }
    }

    private func execute<T: Sendable>(
        requireWrite: Bool,
        operation: (HostRequestContext) async throws -> T
    ) async throws -> T {
        let context: HostRequestContext
        if let boundHost {
            context = try await profileStore.boundRequestContext(for: boundHost, requireWrite: requireWrite)
        } else {
            context = try await profileStore.activeRequestContext()
            guard context.token?.isEmpty == false else {
                throw DomainError.noActiveProfile
            }
            if requireWrite && context.profile.scope != .standard {
                throw DomainError.serverRefused(
                    code: "mobile_readonly",
                    message: "읽기 전용 연결에서는 변경할 수 없습니다."
                )
            }
        }
        return try await profileStore.executeIsolated(context: context, operation: operation)
    }
}

extension WorkspaceClient {
    package func wave3ParityClient() -> LiveWave3ParityClient {
        LiveWave3ParityClient(api: api, profileStore: profiles, boundHost: host)
    }
}
