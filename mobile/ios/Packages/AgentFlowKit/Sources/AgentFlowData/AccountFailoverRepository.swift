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
            let limitsDto = try await OptionalRead.value {
                try await apiClient.get(baseURL: context.profile.baseURL, path: "/api/usage/limits", bearerToken: context.token) as UsageLimitsDTO
            }
            try await profileStore.verifyContextActive(context)
            let windows = limitsDto?.windows ?? []
            let providers = ProviderDirectory(descriptors: snapshot.providers)
            var providerCapabilities: [ProviderId: ProviderAccountCapabilities] = [:]
            for desc in snapshot.providers ?? [] {
                if let caps = desc.capabilities, let pid = providers.id(for: desc.id) {
                    providerCapabilities[pid] = caps
                }
            }
            if let capsMap = accountsDto.providerCapabilities {
                for (rawKey, caps) in capsMap {
                    if let pid = providers.id(for: rawKey), providerCapabilities[pid] == nil {
                        providerCapabilities[pid] = caps
                    }
                }
            }
            let accounts: [ProviderAccountItem] = (accountsDto.accounts ?? []).compactMap { envelope in
                guard let detail = envelope.account, detail.archivedAt == nil else { return nil }
                guard let provider = providers.id(for: detail.providerKind) else { return nil }
                if let detailCaps = detail.capabilities, providerCapabilities[provider] == nil {
                    providerCapabilities[provider] = detailCaps
                }
                let resolvedId = (detail.id?.isEmpty == false ? detail.id : envelope.id) ?? ""
                guard !resolvedId.isEmpty else { return nil }
                let authMode = detail.authMode ?? "subscription_cli"
                let quota = buildQuota(
                    statusSnapshot: envelope.status?.quotaSnapshot,
                    usageMeta: envelope.status?.usage,
                    windows: windows,
                    providers: providers,
                    provider: provider,
                    accountId: resolvedId,
                    authMode: authMode
                )
                return ProviderAccountItem(
                    id: resolvedId,
                    provider: provider,
                    label: detail.label ?? "",
                    authMode: authMode,
                    enabled: detail.enabled ?? true,
                    priority: detail.priority ?? 0,
                    remainingPercent: quota.remainingPercent,
                    isLimited: quota.isLimited,
                    resetsAt: quota.resetsAt,
                    quotaWindows: quota.windows,
                    usageCheckedAt: quota.usageCheckedAt,
                    displayAlias: detail.displayAlias,
                    defaultDisplayNumber: detail.defaultDisplayNumber,
                    verificationState: envelope.status?.verificationState,
                    isolationStatus: envelope.status?.isolationStatus,
                    failureClass: envelope.status?.failureClass,
                    lastCheckedAt: envelope.status?.lastCheckedAt,
                    providerName: providers.name(for: provider),
                    authState: envelope.status?.authState,
                    isDefault: detail.isDefault ?? false
                )
            }
            let multiAccountAvailable = snapshot.capabilities?.items?["providers.multi_account_login"]?.state == "available"
            return AccountFailoverSnapshot(
                policies: Self.byProvider(settingsDto.providers?.accountFailover, in: providers).mapValues(\.domain),
                accounts: accounts,
                allowConversationAccountSwitch: settingsDto.mobile?.allowConversationAccountSwitch ?? false,
                multiAccountLoginAvailable: multiAccountAvailable,
                providerCapabilities: providerCapabilities,
                providers: providers,
                allowAccountManagement: accountsDto.mobileAllowAccountManagement ?? false,
                accountCapabilitiesByProvider: Self.byProvider(accountsDto.accountCapabilitiesByProvider, in: providers)
            )
        }
    }

    private static func byProvider<Value>(_ raw: [String: Value]?, in providers: ProviderDirectory) -> [ProviderId: Value] {
        var result: [ProviderId: Value] = [:]
        for (key, value) in raw ?? [:] {
            guard let id = providers.id(for: key), id == ProviderId(key) else { continue }
            result[id] = value
        }
        return result
    }

    public func patchPolicy(
        provider: ProviderId,
        autoSwitchOnLimit: Bool?,
        backupAccountIds: [String]?
    ) async throws -> [ProviderId: ProviderFailoverPolicyData] {
        throw NSError(
            domain: "AgentFlow.AccountPolicy",
            code: 403,
            userInfo: [NSLocalizedDescriptionKey: "구독 계정 자동 전환은 지원하지 않습니다. 계정 관리는 연결된 컴퓨터에서 수행하세요."]
        )
    }

    private func buildQuota(
        statusSnapshot: ProviderAccountQuotaSnapshotDTO?,
        usageMeta: ProviderAccountUsageMetaDTO?,
        windows: [UsageLimitsDTO.Window],
        providers: ProviderDirectory,
        provider: ProviderId,
        accountId: String,
        authMode: String
    ) -> (remainingPercent: Int?, isLimited: Bool, resetsAt: String?, windows: [AccountQuotaWindowSummary], usageCheckedAt: String?) {
        if authMode == "api_key" {
            return (nil, false, nil, [], usageMeta?.fetchedAt)
        }
        let formatter = ISO8601DateFormatter()
        let snapshotWindows = statusSnapshot?.windows ?? []
        let merged = snapshotWindows + windows.filter {
            providers.id(for: $0.provider) == provider
                && ($0.accountId?.trimmingCharacters(in: .whitespacesAndNewlines) == accountId)
        }
        var seenWindowIds = Set<String>()
        var summaries: [AccountQuotaWindowSummary] = []
        for win in merged {
            guard !(win.stale ?? false),
                  win.status.caseInsensitiveCompare("expired") != .orderedSame,
                  win.status.caseInsensitiveCompare("stale") != .orderedSame else { continue }
            guard seenWindowIds.insert(win.windowId).inserted else { continue }
            let remaining = AccountFailoverProjection.remainingPercent(fromUsed: win.usedPercent)
            let isLimited = win.status.caseInsensitiveCompare("limited") == .orderedSame
            let reset = win.resetsAt?.date.map { formatter.string(from: $0) }
            let displayTitle: String
            let lowered = "\(win.windowId) \(win.label)".lowercased()
            if lowered.contains("5h") || lowered.contains("five") || lowered.contains("session") {
                displayTitle = "5시간 한도"
            } else if lowered.contains("week") || lowered.contains("7d") {
                displayTitle = "주간 한도"
            } else {
                displayTitle = win.label.isEmpty ? win.windowId : win.label
            }
            summaries.append(AccountQuotaWindowSummary(
                id: win.windowId,
                label: displayTitle,
                remainingPercent: remaining,
                isLimited: isLimited,
                resetsAt: reset
            ))
        }
        let snapshotLimited = statusSnapshot?.status?.caseInsensitiveCompare("limited") == .orderedSame
        let isLimited = summaries.contains(where: \.isLimited) || snapshotLimited
        let fallbackRemaining = statusSnapshot?.worstRemainingPercent.map { Int($0.rounded()) }
        let primaryRemaining = summaries.first?.remainingPercent ?? fallbackRemaining
        let firstReset = summaries.first?.resetsAt ?? statusSnapshot?.resetsAt?.date.map { formatter.string(from: $0) }
        let limitedReset = summaries.filter { $0.isLimited || $0.remainingPercent == 0 }.compactMap(\.resetsAt).max()
            ?? statusSnapshot?.limitingResetsAt?.date.map { formatter.string(from: $0) }
        let primaryReset = isLimited || primaryRemaining == 0 ? limitedReset ?? firstReset : firstReset
        return (primaryRemaining, isLimited, primaryReset, summaries, usageMeta?.fetchedAt)
    }
}

extension LiveAccountFailoverRepository {
    package func subscriptions(for profile: RemoteHostProfile) async throws -> MobileSubscriptionPage {
        let context = try await profileStore.boundRequestContext(for: profile, requireWrite: false)
        return try await profileStore.executeIsolated(context: context) { request in
            try await apiClient.get(
                baseURL: request.profile.baseURL, path: "/api/usage/limits", bearerToken: request.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
        }
    }
}
