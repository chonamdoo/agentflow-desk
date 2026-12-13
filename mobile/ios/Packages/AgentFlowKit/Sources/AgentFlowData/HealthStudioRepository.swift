import AgentFlowDomain
import Factory
import Foundation

public extension AgentFlowAPIClient {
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

    public func fetchBotSkillHealthSummary(days: Int) async throws -> BotSkillHealthSummary {
        try await profileStore.executeIsolated { context in
            let dto = try await apiClient.fetchBotSkillHealthSummary(
                baseURL: context.profile.baseURL,
                days: days,
                bearerToken: context.token
            )
            return try HealthStudioDtoMapper.mapHealthSummary(dto)
        }
    }

    public func fetchOncallReproRuns(limit: Int) async throws -> OncallReproRunsSnapshot {
        try await profileStore.executeIsolated { context in
            let dto = try await apiClient.fetchOncallReproRuns(
                baseURL: context.profile.baseURL,
                limit: limit,
                bearerToken: context.token
            )
            return try HealthStudioDtoMapper.mapReproRuns(dto)
        }
    }

    public func createOncallReproPlan(_ input: CreateOncallReproPlanInput) async throws -> OncallReproPlan {
        try await profileStore.executeIsolated { context in
            guard context.profile.scope == .standard else {
                throw DomainError.serverRefused(
                    code: "mobile_readonly",
                    message: "보기 전용으로 연결된 기기에서는 새 재현 계획을 만들 수 없습니다."
                )
            }
            let validated: CreateOncallReproPlanInput
            switch ReproPlanDraftValidation.validate(input) {
            case .success(let clean):
                validated = clean
            case .failure(let error):
                throw DomainError.invalidInput(error.messageKo)
            }
            let envelope = try await apiClient.createOncallReproPlan(
                baseURL: context.profile.baseURL,
                request: CreateOncallReproPlanRequestDTO(from: validated),
                bearerToken: context.token
            )
            return try HealthStudioDtoMapper.mapReproPlan(envelope.plan)
        }
    }

    public func fetchHillClimbRuns(limit: Int) async throws -> HillClimbRunsSnapshot {
        try await profileStore.executeIsolated { context in
            let dto = try await apiClient.fetchHillClimbRuns(
                baseURL: context.profile.baseURL,
                limit: limit,
                bearerToken: context.token
            )
            return HealthStudioDtoMapper.mapHillClimbRuns(dto)
        }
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
