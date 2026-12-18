import AgentFlowAGUI
import AgentFlowDomain
import Foundation

public struct LiveGenUiCardClient: GenUiCardClient {
    private let apiClient: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore

    public init(apiClient: AgentFlowAPIClient, profileStore: RemoteProfileStore) {
        self.apiClient = apiClient
        self.profileStore = profileStore
    }

    public func fetchGenUiCards(host: RemoteHostProfile, botId: String) async throws -> GenUiCardList {
        guard let encodedBot = RemoteHostProfile.encodePathSegment(botId) else {
            throw DomainError.invalidInput("Invalid botId.")
        }
        let context = try await profileStore.boundRequestContext(for: host, requireWrite: true, requireToken: false)
        return try await profileStore.executeIsolated(context: context) { pinned in
            let result = try await apiClient.getData(
                baseURL: pinned.profile.baseURL,
                path: "/api/bots/\(encodedBot)/genui",
                bearerToken: pinned.token,
                accept: "application/json",
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            guard result.response.statusCode == 200, let list = GenUiCardList(data: result.data, botId: botId) else {
                throw DomainError.networkFailure("카드 상태 응답을 확인하지 못했습니다.")
            }
            return list
        }
    }
}
