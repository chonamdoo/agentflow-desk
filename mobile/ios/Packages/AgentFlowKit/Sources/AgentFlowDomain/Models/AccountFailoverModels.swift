import Foundation

public enum AccountFailoverProvider: String, CaseIterable, Identifiable, Sendable, Equatable, Codable, Hashable {
    case claude, codex, agy
    public var id: String { rawValue }
    public var displayName: String {
        switch self { case .claude: return "Claude"; case .codex: return "Codex"; case .agy: return "Antigravity" }
    }
    public init?(wire: String?) {
        switch wire?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "claude", "claude-code": self = .claude
        case "codex": self = .codex
        case "agy", "antigravity": self = .agy
        default: return nil
        }
    }
}

public struct ProviderAccountItem: Identifiable, Sendable, Equatable {
    public let id, label, authMode: String
    public let provider: AccountFailoverProvider
    public let enabled, isLimited: Bool
    public let priority: Int
    public let remainingPercent: Int?
    public let resetsAt: String?
    public init(id: String, provider: AccountFailoverProvider, label: String, authMode: String, enabled: Bool, priority: Int, remainingPercent: Int? = nil, isLimited: Bool = false, resetsAt: String? = nil) {
        self.id = id; self.provider = provider; self.label = label; self.authMode = authMode; self.enabled = enabled
        self.priority = priority; self.remainingPercent = remainingPercent; self.isLimited = isLimited; self.resetsAt = resetsAt
    }
    public var displayLabel: String { label.isEmpty ? id : label }
    public var isSubscriptionCli: Bool { authMode == "subscription_cli" }
}

public struct ProviderFailoverPolicyData: Sendable, Equatable {
    public let autoSwitchOnLimit: Bool
    public let backupAccountIds: [String]
    public init(autoSwitchOnLimit: Bool = false, backupAccountIds: [String] = []) { self.autoSwitchOnLimit = autoSwitchOnLimit; self.backupAccountIds = backupAccountIds }
}

public struct AccountFailoverSnapshot: Sendable, Equatable {
    public let policies: [AccountFailoverProvider: ProviderFailoverPolicyData]
    public let accounts: [ProviderAccountItem]
    public init(policies: [AccountFailoverProvider: ProviderFailoverPolicyData] = [:], accounts: [ProviderAccountItem] = []) { self.policies = policies; self.accounts = accounts }
}

public struct ProviderFailoverSlice: Identifiable, Sendable, Equatable {
    public var id: AccountFailoverProvider { provider }
    public let provider: AccountFailoverProvider
    public let autoSwitchOnLimit, isSaving: Bool
    public let backupAccounts, availableAccounts: [ProviderAccountItem]
    public let errorMessage: String?
    public init(provider: AccountFailoverProvider, autoSwitchOnLimit: Bool = false, backupAccounts: [ProviderAccountItem] = [], availableAccounts: [ProviderAccountItem] = [], isSaving: Bool = false, errorMessage: String? = nil) {
        self.provider = provider; self.autoSwitchOnLimit = autoSwitchOnLimit; self.backupAccounts = backupAccounts
        self.availableAccounts = availableAccounts; self.isSaving = isSaving; self.errorMessage = errorMessage
    }
}

public struct AccountFailoverSettingsSlice: Sendable, Equatable {
    public let isLoading: Bool
    public let errorMessage: String?
    public let slices: [ProviderFailoverSlice]
    public init(isLoading: Bool = false, errorMessage: String? = nil, slices: [ProviderFailoverSlice] = AccountFailoverProjection.defaultSlices()) {
        self.isLoading = isLoading; self.errorMessage = errorMessage; self.slices = slices
    }
}

public enum FailoverNoticeCopy {
    public static let sectionTitle = "프로바이더 계정 자동 전환"
    public static let autoSwitchLabel = "한도 도달 시 백업 계정으로 자동 전환"
    public static let failoverToastTitle = "사용 한도로 백업 계정으로 자동 전환했습니다"
    public static let openSettingsLabel = "설정 열기"
    public static let dismissLabel = "닫기"
    public static let doNotAskAgainNotice = "설정의 프로바이더 계정 화면에서 언제든 끌 수 있습니다. 자동 계정 전환은 각 프로바이더의 이용 정책과 충돌할 수 있으며, 계정 제한 위험은 사용자 본인 계정에 귀속됩니다."
    public static let handoffNotice = "전환 시 최근 대화 맥락이 Desk 대화 기록에서 새 계정 또는 새 모델로 자동 전달됩니다."

    public static func failoverToastBody(provider: String, fromAccount: String, toAccount: String, resetsAt: String?) -> String {
        let reset = resetsAt?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let reset, !reset.isEmpty { return "\(provider)의 \(fromAccount) 계정이 사용 한도에 도달해 \(toAccount) 계정으로 이어서 실행합니다. (기존 계정 초기화 예정: \(reset)) 설정에서 자동 전환을 끌 수 있습니다." }
        return "\(provider)의 \(fromAccount) 계정이 사용 한도에 도달해 \(toAccount) 계정으로 이어서 실행합니다. 설정에서 자동 전환을 끌 수 있습니다."
    }
    public static func allBackupsLimitedTitle(provider: String) -> String { "\(provider) 백업 계정이 모두 사용 한도에 도달했습니다" }
    public static func allBackupsLimitedBody(provider: String, earliestResetsAt: String?) -> String {
        let reset = earliestResetsAt?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let reset, !reset.isEmpty { return "\(provider)에 설정한 백업 계정이 모두 사용 한도에 도달해 자동 전환을 멈췄습니다. 가장 이른 초기화 예정 시각은 \(reset)입니다. 다른 프로바이더로 전환하거나 초기화 뒤 다시 시도해 주세요." }
        return "\(provider)에 설정한 백업 계정이 모두 사용 한도에 도달해 자동 전환을 멈췄습니다. 다른 프로바이더로 전환하거나 한도가 초기화된 뒤 다시 시도해 주세요."
    }
    public static func doNotAskAgainLabel(provider: String) -> String { "다음에 묻지 않기 (\(provider) 한도 도달 시 백업 계정으로 자동 전환)" }
    public static func quotaBadgeLabel(remainingPercent: Int?, isLimited: Bool) -> String {
        if isLimited { return "한도 도달" }
        if let remainingPercent { return "잔여 \(remainingPercent)%" }
        return "잔여량 미확인"
    }
}

public enum AccountFailoverProjection {
    public static func defaultSlices() -> [ProviderFailoverSlice] { AccountFailoverProvider.allCases.map { ProviderFailoverSlice(provider: $0) } }
    public static func buildSlices(snapshot: AccountFailoverSnapshot, savingProviders: Set<AccountFailoverProvider> = [], providerErrors: [AccountFailoverProvider: String] = [:]) -> [ProviderFailoverSlice] {
        AccountFailoverProvider.allCases.map { provider in
            let policy = snapshot.policies[provider] ?? ProviderFailoverPolicyData()
            let providerAccounts = snapshot.accounts.filter { $0.provider == provider }.sorted { $0.priority != $1.priority ? $0.priority < $1.priority : $0.id < $1.id }
            let byId = Dictionary(uniqueKeysWithValues: providerAccounts.map { ($0.id, $0) })
            let backups = policy.backupAccountIds.compactMap { byId[$0] }
            let backupSet = Set(backups.map(\.id))
            return ProviderFailoverSlice(provider: provider, autoSwitchOnLimit: policy.autoSwitchOnLimit, backupAccounts: backups, availableAccounts: providerAccounts.filter { !backupSet.contains($0.id) }, isSaving: savingProviders.contains(provider), errorMessage: providerErrors[provider])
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

    public init(snapshot: AccountFailoverSnapshot = AccountFailoverSnapshot(), savingProviders: Set<AccountFailoverProvider> = [], providerErrors: [AccountFailoverProvider: String] = [:], isLoading: Bool = false, errorMessage: String? = nil, activeFailoverToast: ProviderFailoverNotification? = nil, activeLimitNotice: ProviderLimitReachedNotice? = nil) {
        self.snapshot = snapshot; self.savingProviders = savingProviders; self.providerErrors = providerErrors; self.isLoading = isLoading; self.errorMessage = errorMessage
        self.settingsSlice = AccountFailoverSettingsSlice(isLoading: isLoading, errorMessage: errorMessage, slices: AccountFailoverProjection.buildSlices(snapshot: snapshot, savingProviders: savingProviders, providerErrors: providerErrors))
        self.activeFailoverToast = activeFailoverToast; self.activeLimitNotice = activeLimitNotice
    }

    public mutating func rebuildSlice() {
        settingsSlice = AccountFailoverSettingsSlice(isLoading: isLoading, errorMessage: errorMessage, slices: AccountFailoverProjection.buildSlices(snapshot: snapshot, savingProviders: savingProviders, providerErrors: providerErrors))
    }
}

public enum AccountFailoverIntent: Sendable, Equatable {
    case load, dismissFailoverToast, dismissLimitNotice, dismissShellError, resetForConnectionChange
    case loaded(AccountFailoverSnapshot, generation: Int, startEpoch: Int)
    case loadFailed(String, generation: Int)
    case setAutoSwitch(provider: AccountFailoverProvider, enabled: Bool)
    case moveBackup(provider: AccountFailoverProvider, accountId: String, delta: Int)
    case addBackup(provider: AccountFailoverProvider, accountId: String)
    case removeBackup(provider: AccountFailoverProvider, accountId: String)
    case patchSucceeded(provider: AccountFailoverProvider, policies: [AccountFailoverProvider: ProviderFailoverPolicyData], generation: Int)
    case patchFailed(provider: AccountFailoverProvider, message: String, generation: Int, fromLimitNotice: Bool)
    case receivedRealtime(DeskFailoverRealtimeEvent)
    case enableAutoSwitchFromLimitNotice(ProviderLimitReachedNotice)
}

public enum AccountFailoverEffect: Sendable, Equatable {
    case fetchAll(generation: Int, startEpoch: Int)
    case patchPolicy(provider: AccountFailoverProvider, autoSwitchOnLimit: Bool?, backupAccountIds: [String]?, generation: Int, fromLimitNotice: Bool)
}

public struct AccountFailoverReducer: MviReducer {
    public init() {}
    public func reduce(state: AccountFailoverState, intent: AccountFailoverIntent) -> ReduceResult<AccountFailoverState, AccountFailoverEffect> {
        var next = state
        switch intent {
        case .load:
            next.loadGeneration += 1; next.isLoading = true; next.errorMessage = nil; next.rebuildSlice()
            return ReduceResult(state: next, effects: [.fetchAll(generation: next.loadGeneration, startEpoch: next.policyEpoch)])
        case .loaded(let snapshot, let gen, let startEpoch):
            guard gen == next.loadGeneration else { return ReduceResult(state: next) }
            var merged = snapshot.policies
            for p in AccountFailoverProvider.allCases where next.savingProviders.contains(p) || (next.providerPatchEpochs[p] ?? 0) > startEpoch {
                if let local = next.snapshot.policies[p] { merged[p] = local } else { merged.removeValue(forKey: p) }
            }
            next.snapshot = AccountFailoverSnapshot(policies: merged, accounts: snapshot.accounts)
            next.hasLoadedSnapshot = true; next.isLoading = false; next.errorMessage = nil
            next.providerErrors = next.providerErrors.filter { next.savingProviders.contains($0.key) }
            next.rebuildSlice(); return ReduceResult(state: next)
        case .loadFailed(let message, let gen):
            guard gen == next.loadGeneration else { return ReduceResult(state: next) }
            next.isLoading = false; next.errorMessage = message; next.rebuildSlice(); return ReduceResult(state: next)
        case .setAutoSwitch(let provider, let enabled): return beginPatch(&next, provider: provider, autoSwitchOnLimit: enabled, backupAccountIds: nil)
        case .moveBackup(let provider, let accountId, let delta):
            let ids = currentBackupIds(state: next, provider: provider)
            guard let idx = ids.firstIndex(of: accountId), ids.indices.contains(idx + delta) else { return ReduceResult(state: next) }
            var reordered = ids; let moved = reordered.remove(at: idx); reordered.insert(moved, at: idx + delta)
            return beginPatch(&next, provider: provider, autoSwitchOnLimit: nil, backupAccountIds: reordered)
        case .addBackup(let provider, let accountId):
            let ids = currentBackupIds(state: next, provider: provider); guard !ids.contains(accountId) else { return ReduceResult(state: next) }
            return beginPatch(&next, provider: provider, autoSwitchOnLimit: nil, backupAccountIds: ids + [accountId])
        case .removeBackup(let provider, let accountId):
            let ids = currentBackupIds(state: next, provider: provider); guard ids.contains(accountId) else { return ReduceResult(state: next) }
            return beginPatch(&next, provider: provider, autoSwitchOnLimit: nil, backupAccountIds: ids.filter { $0 != accountId })
        case .patchSucceeded(let provider, let policies, let gen):
            guard gen == next.providerPatchEpochs[provider] else { return ReduceResult(state: next) }
            next.savingProviders.remove(provider); next.providerErrors.removeValue(forKey: provider); next.shellErrorMessage = nil
            var merged = next.snapshot.policies; merged[provider] = policies[provider] ?? ProviderFailoverPolicyData()
            next.snapshot = AccountFailoverSnapshot(policies: merged, accounts: next.snapshot.accounts); next.rebuildSlice(); return ReduceResult(state: next)
        case .patchFailed(let provider, let message, let gen, let fromLimitNotice):
            guard gen == next.providerPatchEpochs[provider] else { return ReduceResult(state: next) }
            next.savingProviders.remove(provider); next.providerErrors[provider] = message
            if fromLimitNotice { next.shellErrorMessage = message }
            next.rebuildSlice(); return ReduceResult(state: next)
        case .receivedRealtime(.failover(let notice)): next.activeFailoverToast = notice; return ReduceResult(state: next)
        case .receivedRealtime(.limitReached(let notice)): next.activeLimitNotice = notice; return ReduceResult(state: next)
        case .enableAutoSwitchFromLimitNotice(let notice):
            next.activeLimitNotice = nil
            guard let provider = AccountFailoverProvider(wire: notice.provider) else { return ReduceResult(state: next) }
            let rec = notice.recommendedBackupAccountId?.trimmingCharacters(in: .whitespacesAndNewlines)
            let backups = (next.hasLoadedSnapshot && rec?.isEmpty == false && currentBackupIds(state: next, provider: provider).isEmpty) ? rec.map { [$0] } : nil
            return beginPatch(&next, provider: provider, autoSwitchOnLimit: true, backupAccountIds: backups, fromLimitNotice: true)
        case .dismissFailoverToast: next.activeFailoverToast = nil; return ReduceResult(state: next)
        case .dismissLimitNotice: next.activeLimitNotice = nil; return ReduceResult(state: next)
        case .dismissShellError: next.shellErrorMessage = nil; return ReduceResult(state: next)
        case .resetForConnectionChange:
            next.loadGeneration += 1; next.policyEpoch += 1; next.providerPatchEpochs = [:]
            next.snapshot = AccountFailoverSnapshot(); next.hasLoadedSnapshot = false; next.savingProviders = []; next.providerErrors = [:]
            next.isLoading = false; next.errorMessage = nil; next.shellErrorMessage = nil
            next.activeFailoverToast = nil; next.activeLimitNotice = nil; next.rebuildSlice(); return ReduceResult(state: next)
        }
    }
    private func beginPatch(_ state: inout AccountFailoverState, provider: AccountFailoverProvider, autoSwitchOnLimit: Bool?, backupAccountIds: [String]?, fromLimitNotice: Bool = false) -> ReduceResult<AccountFailoverState, AccountFailoverEffect> {
        guard !state.savingProviders.contains(provider) else { return ReduceResult(state: state) }
        state.policyEpoch += 1; let gen = state.policyEpoch
        state.providerPatchEpochs[provider] = gen; state.savingProviders.insert(provider)
        state.providerErrors.removeValue(forKey: provider); state.shellErrorMessage = nil; state.rebuildSlice()
        return ReduceResult(state: state, effects: [.patchPolicy(provider: provider, autoSwitchOnLimit: autoSwitchOnLimit, backupAccountIds: backupAccountIds, generation: gen, fromLimitNotice: fromLimitNotice)])
    }
    private func currentBackupIds(state: AccountFailoverState, provider: AccountFailoverProvider) -> [String] {
        state.snapshot.policies[provider]?.backupAccountIds ?? state.settingsSlice.slices.first(where: { $0.provider == provider })?.backupAccounts.map(\.id) ?? []
    }
}
