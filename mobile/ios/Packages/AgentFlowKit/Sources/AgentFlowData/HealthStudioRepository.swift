import AgentFlowDomain
import Factory
import Foundation

public extension AgentFlowAPIClient {
    /// Fetches bot and skill health metrics for the requested rolling window (`1...90` days).
    func fetchBotSkillHealthSummary(
        baseURL: URL,
        days: Int,
        bearerToken: String? = nil
    ) async throws -> BotSkillHealthSummaryDTO {
        let clampedDays = max(1, min(days, 90))
        return try await get(
            baseURL: baseURL,
            path: "/api/bots/health-summary",
            queryItems: [URLQueryItem(name: "days", value: "\(clampedDays)")],
            bearerToken: bearerToken
        )
    }

    /// Fetches persisted on-call sandbox repro plans.
    func fetchOncallReproRuns(
        baseURL: URL,
        limit: Int = HealthStudioConstants.defaultListLimit,
        bearerToken: String? = nil
    ) async throws -> OncallReproRunsResponseDTO {
        let clampedLimit = max(1, min(limit, 100))
        return try await get(
            baseURL: baseURL,
            path: "/api/oncall/repro-runs",
            queryItems: [URLQueryItem(name: "limit", value: "\(clampedLimit)")],
            bearerToken: bearerToken
        )
    }

    /// Creates a new read-only sandbox repro plan on the connected Desk server.
    func createOncallReproPlan(
        baseURL: URL,
        request: CreateOncallReproPlanRequestDTO,
        bearerToken: String? = nil
    ) async throws -> OncallReproPlanEnvelopeDTO {
        try await post(
            baseURL: baseURL,
            path: "/api/oncall/repro-plan",
            body: request,
            bearerToken: bearerToken
        )
    }

    /// Fetches bounded offline hill-climb skill evaluation runs.
    func fetchHillClimbRuns(
        baseURL: URL,
        limit: Int = HealthStudioConstants.defaultListLimit,
        bearerToken: String? = nil
    ) async throws -> HillClimbRunsResponseDTO {
        let clampedLimit = max(1, min(limit, HealthStudioConstants.defaultListLimit))
        return try await get(
            baseURL: baseURL,
            path: "/api/bots/hill-climb-runs",
            queryItems: [URLQueryItem(name: "limit", value: "\(clampedLimit)")],
            bearerToken: bearerToken
        )
    }
}

public final class LiveHealthStudioRepository: HealthStudioRepository, Sendable {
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
        return (profile, await profileStore.bearerToken(for: profile.id))
    }

    public func fetchBotSkillHealthSummary(days: Int) async throws -> BotSkillHealthSummary {
        let (profile, token) = try await activeContext()
        let dto = try await apiClient.fetchBotSkillHealthSummary(
            baseURL: profile.baseURL,
            days: days,
            bearerToken: token
        )
        return try HealthStudioDtoMapper.mapHealthSummary(dto)
    }

    public func fetchOncallReproRuns(limit: Int) async throws -> OncallReproRunsSnapshot {
        let (profile, token) = try await activeContext()
        let dto = try await apiClient.fetchOncallReproRuns(
            baseURL: profile.baseURL,
            limit: limit,
            bearerToken: token
        )
        return try HealthStudioDtoMapper.mapReproRuns(dto)
    }

    public func createOncallReproPlan(_ input: CreateOncallReproPlanInput) async throws -> OncallReproPlan {
        let validated: CreateOncallReproPlanInput
        switch ReproPlanDraftValidation.validate(input) {
        case .success(let clean):
            validated = clean
        case .failure(let error):
            throw DomainError.invalidInput(error.messageKo)
        }
        let (profile, token) = try await activeContext()
        let envelope = try await apiClient.createOncallReproPlan(
            baseURL: profile.baseURL,
            request: CreateOncallReproPlanRequestDTO(from: validated),
            bearerToken: token
        )
        return try HealthStudioDtoMapper.mapReproPlan(envelope.plan)
    }

    public func fetchHillClimbRuns(limit: Int) async throws -> HillClimbRunsSnapshot {
        let (profile, token) = try await activeContext()
        let dto = try await apiClient.fetchHillClimbRuns(
            baseURL: profile.baseURL,
            limit: limit,
            bearerToken: token
        )
        return HealthStudioDtoMapper.mapHillClimbRuns(dto)
    }
}

public extension Container {
    var healthStudioRepository: Factory<any HealthStudioRepository> {
        self {
            LiveHealthStudioRepository(
                apiClient: self.apiClient(),
                profileStore: self.remoteProfileStore()
            )
        }.singleton
    }
}
