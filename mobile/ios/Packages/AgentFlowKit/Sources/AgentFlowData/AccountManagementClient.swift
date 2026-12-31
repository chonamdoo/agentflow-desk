import AgentFlowDomain
import Foundation

private struct LoginCommandRequestDTO: Encodable, Sendable {
    let action: String
    var requestId: String?
    var attemptId: String?
}

private struct LoginSessionDTO: Decodable, Sendable {
    let attemptId: String
    let accountId: String
    let state: String
    let verificationState: String?
    let expiresAt: String?
    let deviceUserCode: String?
    let authorizationUrl: String?

    var domain: ProviderLoginAttempt {
        ProviderLoginAttempt(
            attemptId: attemptId,
            accountId: accountId,
            state: ProviderLoginAttemptState(rawValue: state) ?? .unknown,
            isVerified: verificationState == "verified",
            expiresAt: HostResourcesFormatter.parseSampledAt(expiresAt),
            deviceUserCode: deviceUserCode,
            authorizationURL: LiveAccountManagementRepository.externalLoginURL(authorizationUrl)
        )
    }
}

private struct NewAccountRequestDTO: Encodable, Sendable {
    let providerKind: String
    let authMode = "subscription_cli"
    let profileIsolation = "isolated_dir"
    let label: String?
    let displayAlias: String?
}

private struct NewAccountResponseDTO: Decodable, Sendable {
    let account: ProviderAccountDetailDTO?
}

private struct ReorderAccountsRequestDTO: Encodable, Sendable {
    let orderedIds: [String]
}

private struct AccountImpactDTO: Decodable, Sendable {
    struct Project: Decodable, Sendable { let projectId: String?; let name: String? }
    struct Automation: Decodable, Sendable { let id: String?; let name: String? }
    struct Blocking: Decodable, Sendable { let runningTurns: Int?; let pendingApprovals: Int? }

    let affectedProjects: [Project]?
    let affectedAutomations: [Automation]?
    let blockingWork: Blocking?
}

private struct AccountActionResponseDTO: Decodable, Sendable {}

private struct EmptyAccountBody: Encodable, Sendable {}

public final class LiveAccountManagementRepository: AccountManagementRepository, Sendable {
    private let apiClient: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore
    private let host: RemoteHostProfile
    private let isRelayIsolated: Bool

    public convenience init(apiClient: AgentFlowAPIClient, profileStore: RemoteProfileStore, host: RemoteHostProfile) {
        self.init(apiClient: apiClient, profileStore: profileStore, host: host, isRelayIsolated: MobileOAuthCallbackRelay.isIsolated)
    }

    init(apiClient: AgentFlowAPIClient, profileStore: RemoteProfileStore, host: RemoteHostProfile, isRelayIsolated: Bool) {
        self.apiClient = apiClient
        self.profileStore = profileStore
        self.host = host
        self.isRelayIsolated = isRelayIsolated
    }

    public var canRelayCallback: Bool { !isRelayIsolated }

    static func externalLoginURL(_ raw: String?) -> URL? {
        guard let raw, let parts = URLComponents(string: raw),
              parts.scheme?.lowercased() == "https",
              let host = parts.host, !host.isEmpty,
              !host.unicodeScalars.contains(where: { CharacterSet.whitespacesAndNewlines.union(.controlCharacters).contains($0) }),
              parts.user == nil, parts.password == nil
        else { return nil }
        return parts.url
    }

    private func perform<T: Sendable>(
        _ operation: (URL, String?) async throws -> T
    ) async throws -> T {
        let context = try await profileStore.boundRequestContext(for: host, requireWrite: true)
        return try await profileStore.executeIsolated(context: context) { bound in
            try await operation(bound.profile.baseURL, bound.token)
        }
    }

    private func path(_ id: String, _ suffix: String = "") throws -> String {
        guard let encoded = RemoteHostProfile.encodePathSegment(id) else {
            throw DomainError.invalidInput("유효한 계정 식별자가 아닙니다.")
        }
        return "/api/provider-accounts/\(encoded)\(suffix)"
    }

    private func login(accountId: String, body: LoginCommandRequestDTO) async throws -> ProviderLoginAttempt {
        let target = try path(accountId, "/login-command")
        return try await perform { baseURL, token in
            let dto: LoginSessionDTO = try await apiClient.post(baseURL: baseURL, path: target, body: body, bearerToken: token)
            return dto.domain
        }
    }

    private func post<Body: Encodable & Sendable>(_ target: String, _ body: Body) async throws {
        try await perform { baseURL, token in
            let _: AccountActionResponseDTO = try await apiClient.post(baseURL: baseURL, path: target, body: body, bearerToken: token)
        }
    }

    public func addAccount(provider: ProviderId, alias: String?) async throws -> String {
        return try await perform { baseURL, token in
            let validation = AccountNameRules.validate(alias ?? "", existingNames: [])
            guard case .valid(let name) = validation else {
                throw DomainError.invalidInput(validation.message ?? AccountNameRules.emptyMessage)
            }
            let body = NewAccountRequestDTO(providerKind: provider.wire, label: name, displayAlias: name)
            let dto: NewAccountResponseDTO = try await apiClient.post(
                baseURL: baseURL, path: "/api/provider-accounts", body: body, bearerToken: token
            )
            guard let id = dto.account?.id, !id.isEmpty else {
                throw DomainError.serverRefused(code: "invalid_response", message: "만든 계정 정보를 받지 못했습니다.")
            }
            return id
        }
    }

    public func startLogin(accountId: String, requestId: String) async throws -> ProviderLoginAttempt {
        try await login(accountId: accountId, body: LoginCommandRequestDTO(action: "start", requestId: requestId))
    }

    public func loginStatus(accountId: String, attemptId: String) async throws -> ProviderLoginAttempt {
        try await login(accountId: accountId, body: LoginCommandRequestDTO(action: "status", attemptId: attemptId))
    }

    public func cancelLogin(accountId: String, attemptId: String) async throws {
        _ = try await login(accountId: accountId, body: LoginCommandRequestDTO(action: "cancel", attemptId: attemptId))
    }

    public func relayCallback(attemptId: String, pasted: String) async throws {
        guard !isRelayIsolated else {
            throw DomainError.serverRefused(code: "feature_disabled", message: "붙여넣기 로그인이 꺼져 있습니다.")
        }
        guard let body = MobileOAuthCallbackRelay.request(from: pasted) else {
            throw DomainError.serverRefused(code: "invalid_callback_input", message: "붙여넣은 값을 확인해 주세요.")
        }
        guard let encoded = RemoteHostProfile.encodePathSegment(attemptId) else {
            throw DomainError.invalidInput("유효한 로그인 시도가 아닙니다.")
        }
        do {
            try await post("/api/provider-accounts/login-sessions/\(encoded)/callback", body)
        } catch DomainError.serverRefused(let code, let message) {
            throw DomainError.serverRefused(code: code, message: MobileOAuthCallbackRelay.messageKo(code: code) ?? message)
        }
    }

    public func reorder(accountIds: [String]) async throws {
        try await post("/api/provider-accounts/reorder", ReorderAccountsRequestDTO(orderedIds: accountIds))
    }

    public func probe(accountId: String) async throws {
        try await post(try path(accountId, "/probe"), EmptyAccountBody())
    }

    public func removalImpact(accountId: String) async throws -> AccountRemovalImpact {
        let target = try path(accountId, "/impact")
        return try await perform { baseURL, token in
            let dto: AccountImpactDTO = try await apiClient.get(baseURL: baseURL, path: target, bearerToken: token)
            return AccountRemovalImpact(
                projectNames: (dto.affectedProjects ?? []).compactMap { $0.name ?? $0.projectId },
                automationNames: (dto.affectedAutomations ?? []).compactMap { $0.name ?? $0.id },
                runningTurns: dto.blockingWork?.runningTurns ?? 0,
                pendingApprovals: dto.blockingWork?.pendingApprovals ?? 0
            )
        }
    }

    public func logOut(accountId: String) async throws {
        try await post(try path(accountId, "/logout"), EmptyAccountBody())
    }

    public func deleteAccount(accountId: String) async throws {
        let target = try path(accountId)
        try await perform { baseURL, token in
            try await apiClient.delete(baseURL: baseURL, path: target, bearerToken: token)
        }
    }
}
