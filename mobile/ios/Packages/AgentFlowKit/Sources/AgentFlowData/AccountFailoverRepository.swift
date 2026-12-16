import AgentFlowDomain
import Foundation

public final class LiveAccountFailoverRepository: AccountFailoverRepository, Sendable {
    private let apiClient: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore

    public init(apiClient: AgentFlowAPIClient, profileStore: RemoteProfileStore) {
        self.apiClient = apiClient
        self.profileStore = profileStore
    }

    public func load() async throws -> AccountFailoverSnapshot {
        try await profileStore.executeIsolated { context in
            let snapshot: SnapshotResponseDTO = try await apiClient.get(baseURL: context.profile.baseURL, path: "/api/snapshot", bearerToken: context.token)
            try await profileStore.verifyContextActive(context)
            let settingsDto: DeskSettingsDTO
            if let embedded = snapshot.settings {
                settingsDto = embedded
            } else {
                settingsDto = try await apiClient.get(baseURL: context.profile.baseURL, path: "/api/settings", bearerToken: context.token)
                try await profileStore.verifyContextActive(context)
            }
            let accountsDto: ProviderAccountsResponseDTO = try await apiClient.get(baseURL: context.profile.baseURL, path: "/api/provider-accounts", bearerToken: context.token)
            try await profileStore.verifyContextActive(context)
            let limitsDto = try? await apiClient.get(baseURL: context.profile.baseURL, path: "/api/usage/limits", bearerToken: context.token) as UsageLimitsDTO
            try await profileStore.verifyContextActive(context)
            let windows = limitsDto?.windows ?? []
            let accounts: [ProviderAccountItem] = (accountsDto.accounts ?? []).compactMap { envelope in
                guard let detail = envelope.account, detail.archivedAt == nil else { return nil }
                guard let provider = AccountFailoverProvider(wire: detail.providerKind) else { return nil }
                let resolvedId = (detail.id?.isEmpty == false ? detail.id : envelope.id) ?? ""
                guard !resolvedId.isEmpty else { return nil }
                let quota = summarizeQuota(windows: windows, provider: provider, accountId: resolvedId)
                return ProviderAccountItem(
                    id: resolvedId, provider: provider,
                    label: (detail.label?.isEmpty == false ? detail.label : nil) ?? resolvedId,
                    authMode: detail.authMode ?? "subscription_cli",
                    enabled: detail.enabled ?? true, priority: detail.priority ?? 0,
                    remainingPercent: quota.remainingPercent, isLimited: quota.isLimited, resetsAt: quota.resetsAt
                )
            }
            return AccountFailoverSnapshot(policies: mapPolicies(settingsDto), accounts: accounts)
        }
    }

    public func patchPolicy(provider: AccountFailoverProvider, autoSwitchOnLimit: Bool?, backupAccountIds: [String]?) async throws -> [AccountFailoverProvider: ProviderFailoverPolicyData] {
        try await profileStore.executeIsolated { context in
            let request = AccountFailoverPatchRequestDTO(provider: provider.rawValue, autoSwitchOnLimit: autoSwitchOnLimit, backupAccountIds: backupAccountIds)
            let updated: DeskSettingsDTO = try await apiClient.patch(baseURL: context.profile.baseURL, path: "/api/settings", body: request, bearerToken: context.token)
            return mapPolicies(updated)
        }
    }

    private func mapPolicies(_ dto: DeskSettingsDTO) -> [AccountFailoverProvider: ProviderFailoverPolicyData] {
        guard let rawMap = dto.providers?.accountFailover else { return [:] }
        var out: [AccountFailoverProvider: ProviderFailoverPolicyData] = [:]
        for provider in AccountFailoverProvider.allCases {
            let entry = rawMap[provider.rawValue]
            out[provider] = ProviderFailoverPolicyData(autoSwitchOnLimit: entry?.autoSwitchOnLimit ?? false, backupAccountIds: entry?.backupAccountIds ?? [])
        }
        return out
    }

    private func summarizeQuota(windows: [UsageLimitsDTO.Window], provider: AccountFailoverProvider, accountId: String) -> (remainingPercent: Int?, isLimited: Bool, resetsAt: String?) {
        let matching = windows.filter {
            AccountFailoverProvider(wire: $0.provider) == provider && !($0.stale ?? false)
                && $0.status.caseInsensitiveCompare("expired") != .orderedSame
                && $0.status.caseInsensitiveCompare("stale") != .orderedSame
                && ($0.accountId?.trimmingCharacters(in: .whitespacesAndNewlines) == accountId)
        }
        guard !matching.isEmpty else { return (nil, false, nil) }
        let isLimited = matching.contains { $0.status.caseInsensitiveCompare("limited") == .orderedSame }
        let minRemaining = matching.compactMap { AccountFailoverProjection.remainingPercent(fromUsed: $0.usedPercent) }.min()
        let formatter = ISO8601DateFormatter()
        let resetsAt = matching.compactMap { $0.resetsAt?.date }.min().map { formatter.string(from: $0) }
        return (minRemaining, isLimited, resetsAt)
    }
}

extension LiveAccountFailoverRepository {
    package func subscriptions(for profile: RemoteHostProfile, selected: String?) async throws -> [MobileSubscription] {
        let context = try await profileStore.boundRequestContext(for: profile, requireWrite: false)
        return try await profileStore.executeIsolated(context: context) { request in
            let accounts: ProviderAccountsResponseDTO = try await apiClient.get(
                baseURL: request.profile.baseURL, path: "/api/provider-accounts", bearerToken: request.token
            )
            try await profileStore.verifyContextActive(request)
            let limits: UsageLimitsDTO? = try? await apiClient.get(
                baseURL: request.profile.baseURL, path: "/api/usage/limits", bearerToken: request.token
            )
            return MobileSubscription.groups(accounts: accounts, limits: limits, selected: selected)
        }
    }
}
