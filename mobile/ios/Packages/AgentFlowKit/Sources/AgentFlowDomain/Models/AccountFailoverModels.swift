import Foundation

public struct AccountFailoverProvider: Identifiable, Sendable, Equatable, Codable, Hashable {
    public static let claude = AccountFailoverProvider(rawValue: "claude")
    public static let codex = AccountFailoverProvider(rawValue: "codex")
    public static let agy = AccountFailoverProvider(rawValue: "agy")

    public let rawValue: String
    public var id: String { rawValue }
    public var displayName: String { rawValue }

    public init(rawValue: String) {
        self.rawValue = rawValue.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    }

    public init?(wire: String?) {
        guard let normalized = wire?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !normalized.isEmpty else {
            return nil
        }
        self.rawValue = normalized
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try container.decode(String.self)
        guard let parsed = AccountFailoverProvider(wire: raw) else {
            throw DecodingError.dataCorruptedError(in: container, debugDescription: "Empty provider identifier")
        }
        self = parsed
    }

    public static func resolve(wire: String?, aliases: [String: AccountFailoverProvider]) -> AccountFailoverProvider? {
        guard let parsed = AccountFailoverProvider(wire: wire) else { return nil }
        return aliases[parsed.rawValue] ?? parsed
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(rawValue)
    }
}

public struct ProviderAccountCapabilities: Codable, Sendable, Equatable, Hashable {
    public static let allDisabled = ProviderAccountCapabilities()

    public let officialLogin: Bool
    public let identityVerification: Bool
    public let isolatedMultiProfile: Bool
    public let individualLogout: Bool
    public let concurrentMultiAccount: Bool
    public let perAccountUsageSource: Bool
    public let latestVersionCheck: Bool
    public let optInAutoUpdate: Bool

    public init(
        officialLogin: Bool = false,
        identityVerification: Bool = false,
        isolatedMultiProfile: Bool = false,
        individualLogout: Bool = false,
        concurrentMultiAccount: Bool = false,
        perAccountUsageSource: Bool = false,
        latestVersionCheck: Bool = false,
        optInAutoUpdate: Bool = false
    ) {
        self.officialLogin = officialLogin
        self.identityVerification = identityVerification
        self.isolatedMultiProfile = isolatedMultiProfile
        self.individualLogout = individualLogout
        self.concurrentMultiAccount = concurrentMultiAccount
        self.perAccountUsageSource = perAccountUsageSource
        self.latestVersionCheck = latestVersionCheck
        self.optInAutoUpdate = optInAutoUpdate
    }

    private enum CodingKeys: String, CodingKey {
        case officialLogin
        case identityVerification
        case isolatedMultiProfile
        case individualLogout
        case concurrentMultiAccount
        case perAccountUsageSource
        case latestVersionCheck
        case optInAutoUpdate
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.officialLogin = try container.decodeIfPresent(Bool.self, forKey: .officialLogin) ?? false
        self.identityVerification = try container.decodeIfPresent(Bool.self, forKey: .identityVerification) ?? false
        self.isolatedMultiProfile = try container.decodeIfPresent(Bool.self, forKey: .isolatedMultiProfile) ?? false
        self.individualLogout = try container.decodeIfPresent(Bool.self, forKey: .individualLogout) ?? false
        self.concurrentMultiAccount = try container.decodeIfPresent(Bool.self, forKey: .concurrentMultiAccount) ?? false
        self.perAccountUsageSource = try container.decodeIfPresent(Bool.self, forKey: .perAccountUsageSource) ?? false
        self.latestVersionCheck = try container.decodeIfPresent(Bool.self, forKey: .latestVersionCheck) ?? false
        self.optInAutoUpdate = try container.decodeIfPresent(Bool.self, forKey: .optInAutoUpdate) ?? false
    }

    public var supportsMultiAccount: Bool {
        officialLogin && identityVerification && isolatedMultiProfile
    }

    public var supportsConcurrentMultiAccount: Bool {
        supportsMultiAccount && concurrentMultiAccount
    }

    public var supportsIndividualLogout: Bool {
        isolatedMultiProfile && individualLogout
    }
}

public enum ProviderAccountErrorClassifier {
    public static func messageKo(statusCode: Int?, code: String?) -> String? {
        let normalized = code?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        switch normalized {
        case "account_auto_switch_forbidden":
            return "다른 계정으로 자동 전환하지 않습니다. 연결된 컴퓨터에서 계정을 직접 선택해 주세요."
        case "account_switch_retry_transfer_forbidden":
            return "이전 계정의 요청이나 초안은 다른 계정으로 자동 옮기지 않습니다. 새 대화에서 직접 작성해 주세요."
        case "account_switch_new_session_required":
            return "계정을 바꾸려면 새 대화로 시작해야 합니다."
        case "account_selection_required":
            return "사용할 계정을 직접 선택해야 합니다."
        case "account_unavailable":
            return "선택한 계정을 지금은 사용할 수 없습니다. 연결된 컴퓨터에서 상태를 확인해 주세요."
        case "account_identity_unverified":
            return "아직 신원이 확인되지 않은 계정입니다. 연결된 컴퓨터에서 확인을 마친 뒤 다시 시도해 주세요."
        case "account_login_required":
            return "이 계정은 다시 로그인이 필요합니다. 연결된 컴퓨터에서 공식 CLI 로그인을 마쳐 주세요."
        case "account_multi_login_unsupported":
            return "이 제공자는 아직 다중 계정 로그인을 지원하지 않습니다."
        case "account_concurrent_unsupported":
            return "이 제공자는 여러 계정의 동시 실행을 지원하지 않습니다."
        case "account_logout_unsupported":
            return "이 제공자는 개별 계정 로그아웃을 지원하지 않습니다."
        case "account_switch_blocked":
            return "진행 중인 작업이나 대기 요청이 있어 계정을 바꿀 수 없습니다."
        case "mobile_account_switch_forbidden":
            return "이 기기에서는 새 대화 계정 선택이 허용되지 않았습니다. 연결된 컴퓨터 설정을 확인해 주세요."
        case "owner_required":
            return "이 작업은 연결된 컴퓨터의 소유자만 변경할 수 있습니다."
        case "forbidden":
            if statusCode == 403 {
                return "로그인과 계정 관리는 연결된 컴퓨터에서만 수행할 수 있습니다."
            }
            return nil
        default:
            if statusCode == 403 {
                return "로그인과 계정 관리는 연결된 컴퓨터에서만 수행할 수 있습니다."
            }
            return nil
        }
    }
}

public struct AccountQuotaWindowSummary: Identifiable, Sendable, Equatable {
    public let id: String
    public let label: String
    public let remainingPercent: Int?
    public let isLimited: Bool
    public let resetsAt: String?

    public init(
        id: String,
        label: String,
        remainingPercent: Int?,
        isLimited: Bool,
        resetsAt: String?
    ) {
        self.id = id
        self.label = label
        self.remainingPercent = remainingPercent
        self.isLimited = isLimited
        self.resetsAt = resetsAt
    }
}

public struct ProviderAccountItem: Identifiable, Sendable, Equatable {
    public let id, label, authMode: String
    public let provider: AccountFailoverProvider
    public let providerDisplayName: String?
    public let enabled, isLimited: Bool
    public let priority: Int
    public let remainingPercent: Int?
    public let resetsAt: String?
    public let quotaWindows: [AccountQuotaWindowSummary]
    public let usageCheckedAt: String?
    public let displayAlias: String?
    public let defaultDisplayNumber: Int?
    public let verificationState: String?
    public let isolationStatus: String?
    public let failureClass: String?
    public let lastCheckedAt: String?

    public init(
        id: String,
        provider: AccountFailoverProvider,
        label: String,
        authMode: String,
        enabled: Bool,
        priority: Int,
        remainingPercent: Int? = nil,
        isLimited: Bool = false,
        resetsAt: String? = nil,
        quotaWindows: [AccountQuotaWindowSummary] = [],
        usageCheckedAt: String? = nil,
        displayAlias: String? = nil,
        defaultDisplayNumber: Int? = nil,
        verificationState: String? = nil,
        isolationStatus: String? = nil,
        failureClass: String? = nil,
        lastCheckedAt: String? = nil,
        providerDisplayName: String? = nil
    ) {
        self.id = id
        self.provider = provider
        self.providerDisplayName = providerDisplayName
        self.label = label
        self.authMode = authMode
        self.enabled = enabled
        self.priority = priority
        self.remainingPercent = remainingPercent
        self.isLimited = isLimited
        self.resetsAt = resetsAt
        self.quotaWindows = quotaWindows
        self.usageCheckedAt = usageCheckedAt
        self.displayAlias = displayAlias
        self.defaultDisplayNumber = defaultDisplayNumber
        self.verificationState = verificationState
        self.isolationStatus = isolationStatus
        self.failureClass = failureClass
        self.lastCheckedAt = lastCheckedAt
    }

    public var resolvedProviderName: String {
        if let name = providerDisplayName?.trimmingCharacters(in: .whitespacesAndNewlines), !name.isEmpty {
            return name
        }
        return provider.displayName
    }

    public var displayLabel: String {
        if let alias = displayAlias?.trimmingCharacters(in: .whitespacesAndNewlines), !alias.isEmpty {
            return alias
        }
        if let num = defaultDisplayNumber { return "계정 \(num)" }
        let trimmed = label.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty { return trimmed }
        return id
    }

    public var isSubscriptionCli: Bool { authMode == "subscription_cli" }
    public var isApiKeyBilling: Bool { authMode == "api_key" }
    public var isVerified: Bool {
        enabled && verificationState == "verified"
    }
}

public struct ProviderFailoverPolicyData: Sendable, Equatable {
    public let autoSwitchOnLimit: Bool
    public let backupAccountIds: [String]
    public init(autoSwitchOnLimit: Bool = false, backupAccountIds: [String] = []) {
        self.autoSwitchOnLimit = autoSwitchOnLimit
        self.backupAccountIds = backupAccountIds
    }
}

public struct AccountFailoverSnapshot: Sendable, Equatable {
    public let policies: [AccountFailoverProvider: ProviderFailoverPolicyData]
    public let accounts: [ProviderAccountItem]
    public let allowConversationAccountSwitch: Bool
    public let multiAccountLoginAvailable: Bool
    public let providerCapabilities: [AccountFailoverProvider: ProviderAccountCapabilities]
    public let providerDisplayNames: [AccountFailoverProvider: String]
    public let providerAliases: [String: AccountFailoverProvider]

    public init(
        policies: [AccountFailoverProvider: ProviderFailoverPolicyData] = [:],
        accounts: [ProviderAccountItem] = [],
        allowConversationAccountSwitch: Bool = false,
        multiAccountLoginAvailable: Bool = false,
        providerCapabilities: [AccountFailoverProvider: ProviderAccountCapabilities] = [:],
        providerDisplayNames: [AccountFailoverProvider: String] = [:],
        providerAliases: [String: AccountFailoverProvider] = [:]
    ) {
        self.policies = policies
        self.accounts = accounts
        self.allowConversationAccountSwitch = allowConversationAccountSwitch
        self.multiAccountLoginAvailable = multiAccountLoginAvailable
        self.providerCapabilities = providerCapabilities
        self.providerDisplayNames = providerDisplayNames
        self.providerAliases = providerAliases
    }
}

public struct ProviderFailoverSlice: Identifiable, Sendable, Equatable {
    public var id: AccountFailoverProvider { provider }
    public let provider: AccountFailoverProvider
    public let displayName: String
    public let capabilities: ProviderAccountCapabilities
    public let hasReportedCapabilities: Bool
    public let autoSwitchOnLimit, isSaving: Bool
    public let backupAccounts, availableAccounts: [ProviderAccountItem]
    public let errorMessage: String?

    public var allAccounts: [ProviderAccountItem] {
        var seen = Set<String>()
        var result: [ProviderAccountItem] = []
        for item in backupAccounts + availableAccounts where seen.insert(item.id).inserted {
            result.append(item)
        }
        return result
    }

    public init(
        provider: AccountFailoverProvider,
        displayName: String? = nil,
        capabilities: ProviderAccountCapabilities = .allDisabled,
        hasReportedCapabilities: Bool = false,
        autoSwitchOnLimit: Bool = false,
        backupAccounts: [ProviderAccountItem] = [],
        availableAccounts: [ProviderAccountItem] = [],
        isSaving: Bool = false,
        errorMessage: String? = nil
    ) {
        self.provider = provider
        if let custom = displayName?.trimmingCharacters(in: .whitespacesAndNewlines), !custom.isEmpty {
            self.displayName = custom
        } else {
            self.displayName = provider.displayName
        }
        self.capabilities = capabilities
        self.hasReportedCapabilities = hasReportedCapabilities
        self.autoSwitchOnLimit = autoSwitchOnLimit
        self.backupAccounts = backupAccounts
        self.availableAccounts = availableAccounts
        self.isSaving = isSaving
        self.errorMessage = errorMessage
    }
}

public struct AccountFailoverSettingsSlice: Sendable, Equatable {
    public let isLoading: Bool
    public let errorMessage: String?
    public let slices: [ProviderFailoverSlice]
    public let allowConversationAccountSwitch: Bool
    public let multiAccountLoginAvailable: Bool
    public let selectedNewChatAccounts: [AccountFailoverProvider: String]
    public let providerDisplayNames: [AccountFailoverProvider: String]
    public let providerAliases: [String: AccountFailoverProvider]
    public init(
        isLoading: Bool = false,
        errorMessage: String? = nil,
        slices: [ProviderFailoverSlice] = AccountFailoverProjection.defaultSlices(),
        allowConversationAccountSwitch: Bool = false,
        multiAccountLoginAvailable: Bool = false,
        selectedNewChatAccounts: [AccountFailoverProvider: String] = [:],
        providerDisplayNames: [AccountFailoverProvider: String] = [:],
        providerAliases: [String: AccountFailoverProvider] = [:]
    ) {
        self.isLoading = isLoading
        self.errorMessage = errorMessage
        self.slices = slices
        self.allowConversationAccountSwitch = allowConversationAccountSwitch
        self.multiAccountLoginAvailable = multiAccountLoginAvailable
        self.selectedNewChatAccounts = selectedNewChatAccounts
        self.providerDisplayNames = providerDisplayNames
        self.providerAliases = providerAliases
    }
}

public struct AccountRecoveryBanner: Sendable, Equatable {
    public let title: String
    public let detail: String
    public let actionLabel: String
    public init(title: String, detail: String, actionLabel: String) {
        self.title = title
        self.detail = detail
        self.actionLabel = actionLabel
    }
}

public enum AccountRecoveryClassifier {
    public static func classify(_ account: ProviderAccountItem) -> AccountRecoveryBanner? {
        let fullLabel = "\(account.resolvedProviderName) · \(account.displayLabel)"
        switch account.failureClass {
        case "mobile_unpaired":
            return AccountRecoveryBanner(
                title: "이 기기의 연결이 해제됐어요",
                detail: "연결된 컴퓨터의 기기 연결 설정에서 다시 페어링하세요.",
                actionLabel: "기기 다시 연결"
            )
        case "account_org_mismatch":
            return AccountRecoveryBanner(
                title: "이 대화와 연결된 계정이 달라요",
                detail: "\(fullLabel) 계정이 확인될 때까지 전송을 멈춥니다.",
                actionLabel: "원래 계정 확인"
            )
        case "workspace_permission_denied", "model_restricted":
            return AccountRecoveryBanner(
                title: "이 계정에는 요청한 작업 권한이 없어요",
                detail: "\(fullLabel)의 권한을 확인하세요.",
                actionLabel: "권한 확인"
            )
        case "cli_auth_expired":
            return AccountRecoveryBanner(
                title: "\(fullLabel)에 다시 로그인하세요",
                detail: "연결된 컴퓨터의 설정 → 모델 · 계정에서 공식 CLI 로그인을 마친 뒤 다시 확인하세요.",
                actionLabel: "다시 확인"
            )
        case "host_disconnect", "auth_check_delayed", "network_error", "os_keychain_locked":
            return AccountRecoveryBanner(
                title: "연결을 다시 확인하고 있어요",
                detail: "화면을 유지하며 확인이 끝날 때까지 전송하지 않습니다.",
                actionLabel: "다시 확인"
            )
        case "subscription_limit_exhausted":
            let reset = account.resetsAt?.trimmingCharacters(in: .whitespacesAndNewlines)
            let detail = (reset?.isEmpty == false)
                ? "\(reset!)에 초기화됩니다. 초기화 뒤 같은 계정으로 다시 시도하세요."
                : "초기화 시각은 미제공입니다. 초기화 뒤 같은 계정으로 다시 시도하세요."
            return AccountRecoveryBanner(
                title: "\(fullLabel) 구독 한도에 도달했어요",
                detail: detail,
                actionLabel: "다시 확인"
            )
        case "usage_api_failed":
            let checked = account.usageCheckedAt ?? account.lastCheckedAt
            let detail = checked.map { "마지막 사용량 확인 시각: \($0)" } ?? "마지막 사용량 확인 시각 정보 없음"
            return AccountRecoveryBanner(
                title: "지금은 사용량을 확인할 수 없어요",
                detail: detail,
                actionLabel: "다시 확인"
            )
        default:
            switch account.verificationState {
            case "needs_login":
                return AccountRecoveryBanner(
                    title: "\(fullLabel)에 다시 로그인하세요",
                    detail: "연결된 컴퓨터에서 공식 CLI 로그인을 마친 뒤 다시 확인하세요.",
                    actionLabel: "다시 확인"
                )
            case "unsupported":
                return AccountRecoveryBanner(
                    title: "단일 호스트 로그인만 지원해요",
                    detail: "연결된 컴퓨터의 공식 CLI에서 단일 로그인 상태를 확인하세요.",
                    actionLabel: "다시 확인"
                )
            case "unverified":
                return AccountRecoveryBanner(
                    title: "계정 미확인",
                    detail: "연결된 컴퓨터에서 계정을 확인한 뒤 다시 확인하세요.",
                    actionLabel: "다시 확인"
                )
            default:
                return nil
            }
        }
    }
}

public enum FailoverNoticeCopy {
    public static let sectionTitle = "연결 계정"
    public static let hostManagedBody = "로그인·등록·로그아웃은 연결된 컴퓨터에서만 할 수 있어요. 모바일은 인증 URL이나 기기 코드를 받지 않으며, 허용된 경우에만 새 대화 계정을 직접 고를 수 있어요."
    public static let openSettingsLabel = "연결 계정 보기"
    public static let dismissLabel = "닫기"
    public static let manualRetryNotice = "구독 한도에 도달해도 다른 계정으로 자동 전환하지 않습니다. 초기화 시각 이후 같은 계정으로 직접 다시 시도하거나 새 대화를 시작하세요."

    public static func limitReachedBody(provider: String, resetsAt: String?) -> String {
        let reset = resetsAt?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let reset, !reset.isEmpty {
            return "\(provider) 계정이 구독 한도에 도달했습니다. 초기화 예정 시각은 \(reset)입니다. \(manualRetryNotice)"
        }
        return "\(provider) 계정이 구독 한도에 도달했습니다. 초기화 시각은 미제공입니다. \(manualRetryNotice)"
    }

    public static func quotaBadgeLabel(remainingPercent: Int?, isLimited: Bool) -> String {
        if isLimited { return "한도 도달 (0%)" }
        if let remainingPercent { return "잔여 \(remainingPercent)%" }
        return "정보 미제공"
    }
}

public enum AccountFailoverProjection {
    public static func defaultSlices() -> [ProviderFailoverSlice] {
        []
    }

    public static func buildSlices(
        snapshot: AccountFailoverSnapshot,
        savingProviders: Set<AccountFailoverProvider> = [],
        providerErrors: [AccountFailoverProvider: String] = [:]
    ) -> [ProviderFailoverSlice] {
        var providers = Set<AccountFailoverProvider>()
        providers.formUnion(snapshot.accounts.map(\.provider))
        providers.formUnion(snapshot.providerCapabilities.keys)
        providers.formUnion(snapshot.providerDisplayNames.keys)
        providers.formUnion(savingProviders)
        providers.formUnion(providerErrors.keys)
        return providers
            .sorted { $0.rawValue < $1.rawValue }
            .map { provider in
                let providerAccounts = snapshot.accounts
                    .filter { $0.provider == provider }
                    .sorted { lhs, rhs in
                        let lOrd = lhs.defaultDisplayNumber ?? (lhs.priority + 1)
                        let rOrd = rhs.defaultDisplayNumber ?? (rhs.priority + 1)
                        return lOrd != rOrd ? lOrd < rOrd : lhs.id < rhs.id
                    }
                let reportedCapabilities = snapshot.providerCapabilities[provider]
                let resolvedName = snapshot.providerDisplayNames[provider]
                    ?? providerAccounts.first?.providerDisplayName
                return ProviderFailoverSlice(
                    provider: provider,
                    displayName: resolvedName,
                    capabilities: reportedCapabilities ?? .allDisabled,
                    hasReportedCapabilities: reportedCapabilities != nil,
                    autoSwitchOnLimit: false,
                    backupAccounts: [],
                    availableAccounts: providerAccounts,
                    isSaving: savingProviders.contains(provider),
                    errorMessage: providerErrors[provider]
                )
            }
    }

    public static func remainingPercent(fromUsed usedPercent: Double?) -> Int? {
        guard let usedPercent else { return nil }
        return min(100, max(0, Int((100.0 - usedPercent).rounded())))
    }
}

public struct ProviderFailoverNotification: Sendable, Equatable {
    public let scope, reason, fromProvider, targetId: String
    public let fromAccountLabel, toProvider, toAccountLabel, resetsAt, projectId, title, body: String?
    public init(scope: String, reason: String, fromProvider: String, fromAccountLabel: String?, toProvider: String?, toAccountLabel: String?, resetsAt: String?, targetId: String, projectId: String?, title: String?, body: String?) {
        self.scope = scope; self.reason = reason; self.fromProvider = fromProvider; self.fromAccountLabel = fromAccountLabel
        self.toProvider = toProvider; self.toAccountLabel = toAccountLabel; self.resetsAt = resetsAt
        self.targetId = targetId; self.projectId = projectId; self.title = title; self.body = body
    }
}

public struct ProviderLimitReachedNotice: Identifiable, Sendable, Equatable {
    public var id: String { "\(sessionId)|\(provider)|\(accountId ?? "")|\(message)" }
    public let sessionId, provider, message: String
    public let projectId, model, accountId, accountLabel, resetsAt, recommendedBackupAccountId, recommendedBackupAccountLabel, lastPrompt: String?
    public let allBackupsLimited: Bool
    public init(sessionId: String, projectId: String?, provider: String, model: String?, accountId: String?, accountLabel: String?, resetsAt: String?, allBackupsLimited: Bool, recommendedBackupAccountId: String?, recommendedBackupAccountLabel: String?, message: String, lastPrompt: String?) {
        self.sessionId = sessionId; self.projectId = projectId; self.provider = provider; self.model = model
        self.accountId = accountId; self.accountLabel = accountLabel; self.resetsAt = resetsAt
        self.allBackupsLimited = allBackupsLimited; self.recommendedBackupAccountId = recommendedBackupAccountId
        self.recommendedBackupAccountLabel = recommendedBackupAccountLabel; self.message = message; self.lastPrompt = lastPrompt
    }
}

public enum DeskFailoverRealtimeEvent: Sendable, Equatable {
    case failover(ProviderFailoverNotification)
    case limitReached(ProviderLimitReachedNotice)
}

public struct AccountFailoverState: Sendable, Equatable {
    public var snapshot: AccountFailoverSnapshot
    public var savingProviders: Set<AccountFailoverProvider>
    public var providerErrors: [AccountFailoverProvider: String]
    public var isLoading: Bool
    public var errorMessage, shellErrorMessage: String?
    public var settingsSlice: AccountFailoverSettingsSlice
    public var activeFailoverToast: ProviderFailoverNotification?
    public var activeLimitNotice: ProviderLimitReachedNotice?
    public var loadGeneration: Int = 0
    public var policyEpoch: Int = 0
    public var hasLoadedSnapshot: Bool = false
    public var providerPatchEpochs: [AccountFailoverProvider: Int] = [:]
    public var selectedNewChatAccounts: [AccountFailoverProvider: String] = [:]

    public init(
        snapshot: AccountFailoverSnapshot = AccountFailoverSnapshot(),
        savingProviders: Set<AccountFailoverProvider> = [],
        providerErrors: [AccountFailoverProvider: String] = [:],
        isLoading: Bool = false,
        errorMessage: String? = nil,
        activeFailoverToast: ProviderFailoverNotification? = nil,
        activeLimitNotice: ProviderLimitReachedNotice? = nil,
        selectedNewChatAccounts: [AccountFailoverProvider: String] = [:]
    ) {
        self.snapshot = snapshot
        self.savingProviders = savingProviders
        self.providerErrors = providerErrors
        self.isLoading = isLoading
        self.errorMessage = errorMessage
        self.selectedNewChatAccounts = selectedNewChatAccounts
        self.settingsSlice = AccountFailoverSettingsSlice(
            isLoading: isLoading,
            errorMessage: errorMessage,
            slices: AccountFailoverProjection.buildSlices(snapshot: snapshot, savingProviders: savingProviders, providerErrors: providerErrors),
            allowConversationAccountSwitch: snapshot.allowConversationAccountSwitch,
            multiAccountLoginAvailable: snapshot.multiAccountLoginAvailable,
            selectedNewChatAccounts: selectedNewChatAccounts,
            providerDisplayNames: snapshot.providerDisplayNames,
            providerAliases: snapshot.providerAliases
        )
        self.activeFailoverToast = activeFailoverToast
        self.activeLimitNotice = activeLimitNotice
    }

    public mutating func rebuildSlice() {
        settingsSlice = AccountFailoverSettingsSlice(
            isLoading: isLoading,
            errorMessage: errorMessage,
            slices: AccountFailoverProjection.buildSlices(snapshot: snapshot, savingProviders: savingProviders, providerErrors: providerErrors),
            allowConversationAccountSwitch: snapshot.allowConversationAccountSwitch,
            multiAccountLoginAvailable: snapshot.multiAccountLoginAvailable,
            selectedNewChatAccounts: selectedNewChatAccounts,
            providerDisplayNames: snapshot.providerDisplayNames,
            providerAliases: snapshot.providerAliases
        )
    }
}

public enum AccountFailoverIntent: Sendable, Equatable {
    case load, dismissFailoverToast, dismissLimitNotice, dismissShellError, resetForConnectionChange
    case loaded(AccountFailoverSnapshot, generation: Int, startEpoch: Int)
    case loadFailed(String, generation: Int)
    case selectConversationAccount(provider: AccountFailoverProvider, accountId: String)
    case receivedRealtime(DeskFailoverRealtimeEvent)
}

public enum AccountFailoverEffect: Sendable, Equatable {
    case fetchAll(generation: Int, startEpoch: Int)
}

public struct AccountFailoverReducer: MviReducer {
    public init() {}
    public func reduce(state: AccountFailoverState, intent: AccountFailoverIntent) -> ReduceResult<AccountFailoverState, AccountFailoverEffect> {
        var next = state
        switch intent {
        case .load:
            next.loadGeneration += 1
            next.isLoading = true
            next.errorMessage = nil
            next.rebuildSlice()
            return ReduceResult(state: next, effects: [.fetchAll(generation: next.loadGeneration, startEpoch: next.policyEpoch)])
        case .loaded(let snapshot, let gen, _):
            guard gen == next.loadGeneration else { return ReduceResult(state: next) }
            next.snapshot = AccountFailoverSnapshot(
                policies: [:],
                accounts: snapshot.accounts,
                allowConversationAccountSwitch: snapshot.allowConversationAccountSwitch,
                multiAccountLoginAvailable: snapshot.multiAccountLoginAvailable,
                providerCapabilities: snapshot.providerCapabilities,
                providerDisplayNames: snapshot.providerDisplayNames,
                providerAliases: snapshot.providerAliases
            )
            if !snapshot.allowConversationAccountSwitch {
                next.selectedNewChatAccounts = [:]
            } else {
                next.selectedNewChatAccounts = next.selectedNewChatAccounts.filter { provider, accountId in
                    snapshot.accounts.contains { $0.provider == provider && $0.id == accountId && $0.isVerified }
                }
            }
            next.hasLoadedSnapshot = true
            next.isLoading = false
            next.errorMessage = nil
            next.providerErrors = [:]
            next.rebuildSlice()
            return ReduceResult(state: next)
        case .loadFailed(let message, let gen):
            guard gen == next.loadGeneration else { return ReduceResult(state: next) }
            next.isLoading = false
            next.errorMessage = message
            next.rebuildSlice()
            return ReduceResult(state: next)
        case .selectConversationAccount(let provider, let accountId):
            guard next.snapshot.allowConversationAccountSwitch,
                  next.snapshot.accounts.contains(where: { $0.provider == provider && $0.id == accountId && $0.isVerified }) else {
                return ReduceResult(state: next)
            }
            next.selectedNewChatAccounts[provider] = accountId
            next.rebuildSlice()
            return ReduceResult(state: next)
        case .receivedRealtime(.failover(let notice)):
            next.activeFailoverToast = notice
            return ReduceResult(state: next)
        case .receivedRealtime(.limitReached(let notice)):
            next.activeLimitNotice = notice
            return ReduceResult(state: next)
        case .dismissFailoverToast:
            next.activeFailoverToast = nil
            return ReduceResult(state: next)
        case .dismissLimitNotice:
            next.activeLimitNotice = nil
            return ReduceResult(state: next)
        case .dismissShellError:
            next.shellErrorMessage = nil
            return ReduceResult(state: next)
        case .resetForConnectionChange:
            next.loadGeneration += 1
            next.policyEpoch += 1
            next.providerPatchEpochs = [:]
            next.selectedNewChatAccounts = [:]
            next.snapshot = AccountFailoverSnapshot()
            next.hasLoadedSnapshot = false
            next.savingProviders = []
            next.providerErrors = [:]
            next.isLoading = false
            next.errorMessage = nil
            next.shellErrorMessage = nil
            next.activeFailoverToast = nil
            next.activeLimitNotice = nil
            next.rebuildSlice()
            return ReduceResult(state: next)
        }
    }
}
