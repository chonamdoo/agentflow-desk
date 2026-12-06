import AgentFlowDomain
import Foundation

public final class LiveAccountFailoverRepository: AccountFailoverRepository, Sendable {
    private let apiClient: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore

    public init(apiClient: AgentFlowAPIClient, profileStore: RemoteProfileStore) {
        self.apiClient = apiClient
        self.profileStore = profileStore
    }

    private func activeContext() async throws -> (profile: RemoteHostProfile, token: String?) {
        guard let profile = await profileStore.activeProfile() else { throw DomainError.noActiveProfile }
        return (profile, await profileStore.bearerToken(for: profile.id))
    }

    public func load() async throws -> AccountFailoverSnapshot {
        let (profile, token) = try await activeContext()
        let snapshot: SnapshotResponseDTO = try await apiClient.get(baseURL: profile.baseURL, path: "/api/snapshot", bearerToken: token)
        let settingsDto: DeskSettingsDTO
        if let embedded = snapshot.settings {
            settingsDto = embedded
        } else {
            settingsDto = try await apiClient.get(baseURL: profile.baseURL, path: "/api/settings", bearerToken: token)
        }
        let accountsDto: ProviderAccountsResponseDTO = try await apiClient.get(baseURL: profile.baseURL, path: "/api/provider-accounts", bearerToken: token)
        let limitsDto = try? await apiClient.get(baseURL: profile.baseURL, path: "/api/usage/limits", bearerToken: token) as UsageLimitsDTO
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

    public func patchPolicy(provider: AccountFailoverProvider, autoSwitchOnLimit: Bool?, backupAccountIds: [String]?) async throws -> [AccountFailoverProvider: ProviderFailoverPolicyData] {
        let (profile, token) = try await activeContext()
        let request = AccountFailoverPatchRequestDTO(provider: provider.rawValue, autoSwitchOnLimit: autoSwitchOnLimit, backupAccountIds: backupAccountIds)
        let updated: DeskSettingsDTO = try await apiClient.patch(baseURL: profile.baseURL, path: "/api/settings", body: request, bearerToken: token)
        return mapPolicies(updated)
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
