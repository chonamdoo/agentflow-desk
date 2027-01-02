import Foundation

public struct ModelServiceTier: Codable, Hashable, Sendable, Identifiable {
    public let id: String
    public let label: String
    public let description: String?

    public init(id: String, label: String, description: String? = nil) {
        self.id = id.trimmingCharacters(in: .whitespacesAndNewlines)
        self.label = label.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanDescription = description?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.description = (cleanDescription?.isEmpty == false) ? cleanDescription : nil
    }

    public static func defaultLabel(for id: String) -> String {
        switch id.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "standard", "":
            return "보통"
        case "fast":
            return "빠름"
        case "ultrafast":
            return "초고속"
        default:
            return id.trimmingCharacters(in: .whitespacesAndNewlines)
        }
    }

    public static func normalizedSelectedId(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !trimmed.isEmpty,
              trimmed != "standard" else {
            return nil
        }
        return trimmed
    }

    public func matchesId(_ candidate: String?) -> Bool {
        guard let normalized = Self.normalizedSelectedId(candidate) else { return false }
        return id.caseInsensitiveCompare(normalized) == .orderedSame
    }
}

public struct ModelPreferences: Hashable, Sendable {
    public static let empty = ModelPreferences()

    public let hidden: [String: [String]]

    public init(hidden: [String: [String]] = [:]) {
        self.hidden = hidden
    }

    public func filteringHiddenModels(
        in models: [ComposerModel],
        selected: ComposerModel? = nil,
        currentModel: String? = nil,
        currentProvider: String? = nil,
        currentAccountId: String? = nil
    ) -> [ComposerModel] {
        guard !hidden.isEmpty, !models.isEmpty else { return models }
        var normalizedHidden: [String: Set<String>] = [:]
        for (provider, ids) in hidden {
            let key = provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard !key.isEmpty else { continue }
            let cleanIds = ids
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
                .filter { !$0.isEmpty }
            if !cleanIds.isEmpty {
                normalizedHidden[key, default: []].formUnion(cleanIds)
            }
        }
        let cleanCurrentModel = currentModel?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanCurrentProvider = currentProvider?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanCurrentAccount = currentAccountId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let selectedProvider = selected?.provider.trimmingCharacters(in: .whitespacesAndNewlines)
        return models.filter { option in
            let providerKey = option.provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let modelKey = option.model.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard let hiddenIds = normalizedHidden[providerKey], hiddenIds.contains(modelKey) else {
                return true
            }
            if let selected, !selected.isDefaultReset,
               selected.accountId == option.accountId,
               selected.model.caseInsensitiveCompare(option.model) == .orderedSame,
               selectedProvider.map({ $0.isEmpty || option.provider.caseInsensitiveCompare($0) == .orderedSame }) ?? true {
                return true
            }
            if let cleanCurrentModel, !cleanCurrentModel.isEmpty,
               (option.model.caseInsensitiveCompare(cleanCurrentModel) == .orderedSame ||
                option.label.caseInsensitiveCompare(cleanCurrentModel) == .orderedSame),
               cleanCurrentProvider.map({ $0.isEmpty || option.provider.caseInsensitiveCompare($0) == .orderedSame }) ?? true,
               cleanCurrentAccount.map({ $0.isEmpty || option.accountId == $0 }) ?? true {
                return true
            }
            return false
        }
    }
}

public struct ComposerModel: Decodable, Hashable, Sendable {
    public static let defaultModelId = "default"

    public let accountId: String
    public let provider: String
    public let providerLabel: String?
    public let model: String
    public let label: String
    public let efforts: [String]
    public let defaultEffort: String?
    public let effort: String?
    public let clearEffort: Bool
    public let serviceTiers: [ModelServiceTier]
    public let serviceTier: String?
    public let clearServiceTier: Bool
    public let isDefaultReset: Bool

    private enum CodingKeys: String, CodingKey {
        case accountId
        case provider
        case providerLabel
        case model
        case label
        case efforts
        case defaultEffort
        case effort
        case serviceTiers
        case tierNotes
        case serviceTier
    }

    public init(
        accountId: String,
        provider: String,
        model: String,
        label: String,
        providerLabel: String? = nil,
        efforts: [String] = [],
        defaultEffort: String? = nil,
        effort: String? = nil,
        clearEffort: Bool = false,
        serviceTiers: [ModelServiceTier] = [],
        serviceTier: String? = nil,
        clearServiceTier: Bool = false,
        isDefaultReset: Bool = false
    ) {
        self.accountId = accountId
        self.provider = provider
        self.providerLabel = providerLabel
        self.model = model
        self.label = label
        self.efforts = efforts
        self.defaultEffort = defaultEffort
        self.effort = effort
        self.clearEffort = clearEffort
        self.serviceTiers = serviceTiers.filter { ModelServiceTier.normalizedSelectedId($0.id) != nil }
        self.serviceTier = ModelServiceTier.normalizedSelectedId(serviceTier)
        self.clearServiceTier = clearServiceTier
        self.isDefaultReset = isDefaultReset
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        accountId = try container.decode(String.self, forKey: .accountId)
        provider = try container.decode(String.self, forKey: .provider)
        providerLabel = try container.decodeIfPresent(String.self, forKey: .providerLabel)
        model = try container.decode(String.self, forKey: .model)
        label = try container.decode(String.self, forKey: .label)
        efforts = try container.decodeIfPresent([String].self, forKey: .efforts) ?? []
        defaultEffort = try container.decodeIfPresent(String.self, forKey: .defaultEffort)
        effort = try container.decodeIfPresent(String.self, forKey: .effort)
        clearEffort = false
        let tierNotes = try container.decodeIfPresent([String: String].self, forKey: .tierNotes) ?? [:]
        let resolvedTiers: [ModelServiceTier]
        if let decodedTiers = try? container.decodeIfPresent([ModelServiceTier].self, forKey: .serviceTiers) {
            resolvedTiers = decodedTiers.filter { ModelServiceTier.normalizedSelectedId($0.id) != nil }
        } else if let rawTierIds = try? container.decodeIfPresent([String].self, forKey: .serviceTiers) {
            resolvedTiers = rawTierIds.compactMap { rawId in
                guard let normalized = ModelServiceTier.normalizedSelectedId(rawId) else { return nil }
                let note = tierNotes[rawId] ?? tierNotes[normalized]
                return ModelServiceTier(
                    id: normalized,
                    label: ModelServiceTier.defaultLabel(for: normalized),
                    description: note
                )
            }
        } else {
            resolvedTiers = []
        }
        serviceTiers = resolvedTiers
        let rawTier = try container.decodeIfPresent(String.self, forKey: .serviceTier)
        let normalizedTier = ModelServiceTier.normalizedSelectedId(rawTier)
        serviceTier = normalizedTier.flatMap { candidate in
            resolvedTiers.contains(where: { $0.matchesId(candidate) }) ? candidate : nil
        }
        clearServiceTier = false
        isDefaultReset = false
    }

    public static func isDefaultModelName(_ raw: String?) -> Bool {
        raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == defaultModelId
    }

    public static func defaultReset(provider: String) -> ComposerModel? {
        let trimmed = provider.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        return ComposerModel(
            accountId: "",
            provider: trimmed,
            model: defaultModelId,
            label: "기본 모델",
            providerLabel: nil,
            efforts: [],
            defaultEffort: nil,
            effort: nil,
            clearEffort: false,
            serviceTiers: [],
            serviceTier: nil,
            clearServiceTier: false,
            isDefaultReset: true
        )
    }

    public func withEffort(_ selectedEffort: String?) -> ComposerModel {
        guard !isDefaultReset else { return self }
        let normalized = selectedEffort?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let cleaned = (normalized?.isEmpty == false) ? normalized : nil
        return ComposerModel(
            accountId: accountId,
            provider: provider,
            model: model,
            label: label,
            providerLabel: providerLabel,
            efforts: efforts,
            defaultEffort: defaultEffort,
            effort: cleaned,
            clearEffort: cleaned == nil,
            serviceTiers: serviceTiers,
            serviceTier: serviceTier,
            clearServiceTier: clearServiceTier
        )
    }

    public func withServiceTier(_ selectedTier: String?) -> ComposerModel {
        guard !isDefaultReset else { return self }
        let normalized = ModelServiceTier.normalizedSelectedId(selectedTier)
        let cleaned = normalized.flatMap { candidate in
            serviceTiers.contains(where: { $0.matchesId(candidate) }) ? candidate : nil
        }
        return ComposerModel(
            accountId: accountId,
            provider: provider,
            model: model,
            label: label,
            providerLabel: providerLabel,
            efforts: efforts,
            defaultEffort: defaultEffort,
            effort: effort,
            clearEffort: clearEffort,
            serviceTiers: serviceTiers,
            serviceTier: cleaned,
            clearServiceTier: cleaned == nil
        )
    }

    public func preservingDefaultEffortState() -> ComposerModel {
        guard !isDefaultReset else { return self }
        return ComposerModel(
            accountId: accountId,
            provider: provider,
            model: model,
            label: label,
            providerLabel: providerLabel,
            efforts: efforts,
            defaultEffort: defaultEffort,
            effort: nil,
            clearEffort: false,
            serviceTiers: serviceTiers,
            serviceTier: nil,
            clearServiceTier: false
        )
    }
}

public enum ComposerModelTarget: Equatable, Sendable {
    case bot(String)
    case session(String)
}

public struct ComposerUsageScope: Hashable, Sendable {
    let hostID: String
    let baseURL: URL
    let environmentID: String?
    public let sessionID: String

    public init(profile: RemoteHostProfile, sessionID: String) {
        hostID = profile.id
        baseURL = profile.baseURL
        environmentID = profile.environmentId
        self.sessionID = sessionID
    }
}

public struct SessionCompactionPolicy: Codable, Equatable, Hashable, Sendable {
    public let owner: String
    public let source: String
    public let inheritedFrom: String?
    public let thresholdPercent: Int?
    public let thresholdTokens: Int?
    public let wouldTrigger: Bool?
    public let recentMessagesWindow: Int?
    public let scope: String?
    public let conversationId: String?
    public let autoCompactCount: Int
    public let manualCompactCount: Int
    public let totalCompactCount: Int
    public let deskCompactCount: Int
    public let providerCompactCount: Int
    public let countStatus: String?

    public init(
        owner: String = "provider",
        source: String = "provider_default",
        inheritedFrom: String? = nil,
        thresholdPercent: Int? = nil,
        thresholdTokens: Int? = nil,
        wouldTrigger: Bool? = nil,
        recentMessagesWindow: Int? = nil,
        scope: String? = nil,
        conversationId: String? = nil,
        autoCompactCount: Int = 0,
        manualCompactCount: Int = 0,
        totalCompactCount: Int = 0,
        deskCompactCount: Int = 0,
        providerCompactCount: Int = 0,
        countStatus: String? = nil
    ) {
        self.owner = owner
        self.source = source
        self.inheritedFrom = inheritedFrom
        self.thresholdPercent = thresholdPercent
        self.thresholdTokens = thresholdTokens
        self.wouldTrigger = wouldTrigger
        self.recentMessagesWindow = recentMessagesWindow
        self.scope = scope
        self.conversationId = conversationId
        self.autoCompactCount = autoCompactCount
        self.manualCompactCount = manualCompactCount
        self.totalCompactCount = totalCompactCount
        self.deskCompactCount = deskCompactCount
        self.providerCompactCount = providerCompactCount
        self.countStatus = countStatus
    }

    private enum CodingKeys: String, CodingKey {
        case owner
        case source
        case inheritedFrom
        case thresholdPercent
        case thresholdTokens
        case wouldTrigger
        case recentMessagesWindow
        case scope
        case conversationId
        case autoCompactCount
        case manualCompactCount
        case totalCompactCount
        case deskCompactCount
        case providerCompactCount
        case countStatus
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.owner = try container.decodeIfPresent(String.self, forKey: .owner) ?? "provider"
        self.source = try container.decodeIfPresent(String.self, forKey: .source) ?? "provider_default"
        self.inheritedFrom = try container.decodeIfPresent(String.self, forKey: .inheritedFrom)
        self.thresholdPercent = try container.decodeIfPresent(Int.self, forKey: .thresholdPercent)
        self.thresholdTokens = try container.decodeIfPresent(Int.self, forKey: .thresholdTokens)
        self.wouldTrigger = try container.decodeIfPresent(Bool.self, forKey: .wouldTrigger)
        self.recentMessagesWindow = try container.decodeIfPresent(Int.self, forKey: .recentMessagesWindow)
        self.scope = try container.decodeIfPresent(String.self, forKey: .scope)
        self.conversationId = try container.decodeIfPresent(String.self, forKey: .conversationId)
        self.autoCompactCount = try container.decodeIfPresent(Int.self, forKey: .autoCompactCount) ?? 0
        self.manualCompactCount = try container.decodeIfPresent(Int.self, forKey: .manualCompactCount) ?? 0
        self.totalCompactCount = try container.decodeIfPresent(Int.self, forKey: .totalCompactCount)
            ?? (self.autoCompactCount + self.manualCompactCount)
        self.deskCompactCount = try container.decodeIfPresent(Int.self, forKey: .deskCompactCount) ?? 0
        self.providerCompactCount = try container.decodeIfPresent(Int.self, forKey: .providerCompactCount) ?? 0
        self.countStatus = try container.decodeIfPresent(String.self, forKey: .countStatus)
    }

    public var hasSessionOverride: Bool {
        source == "session_override" || source == "session_provider_delegation"
    }

    public var sourceLabelKo: String {
        switch source {
        case "session_override":
            return "세션 설정"
        case "session_provider_delegation":
            return "세션 설정 · 제공자 위임"
        case "user_setting":
            return "전역 설정 상속"
        case "provider_default":
            return "제공자 기본 위임"
        case "desk_bot_window":
            return "Nara 직접 요약 (최근 \(recentMessagesWindow ?? 20)개)"
        case "desk_bot_threshold":
            return "Nara 봇 문맥 임계값"
        default:
            return source
        }
    }

    public var ownerLabelKo: String {
        switch owner.lowercased() {
        case "session":
            return "이 세션"
        case "user", "global":
            return "전역 사용자 설정"
        case "desk":
            return "Nara 직접 관리"
        case "provider":
            return "제공자 기본 정책"
        default:
            return owner
        }
    }
}

public enum SessionCompactionUpdateMode: String, Codable, Sendable, Equatable, Hashable {
    case custom
    case provider
    case inherit
}

public struct ComposerUsage: Decodable, Equatable, Sendable {
    public let model: String?
    public let usageStatus: String
    public let usedTokens: Int?
    public let remainingTokens: Int?
    public let contextWindowTokens: Int?
    public let usedPercent: Double?
    public let compaction: SessionCompactionPolicy?

    public init(
        model: String? = nil,
        usageStatus: String,
        usedTokens: Int? = nil,
        remainingTokens: Int? = nil,
        contextWindowTokens: Int? = nil,
        usedPercent: Double? = nil,
        compaction: SessionCompactionPolicy? = nil
    ) {
        self.model = model
        self.usageStatus = usageStatus
        self.usedTokens = usedTokens
        self.remainingTokens = remainingTokens
        self.contextWindowTokens = contextWindowTokens
        self.usedPercent = usedPercent
        self.compaction = compaction
    }

    public var isObserved: Bool {
        usageStatus == "observed"
    }

    public var isObservedZero: Bool {
        usageStatus == "observed" && usedTokens == 0
    }

    public var percent: Double? {
        guard usageStatus == "observed", let usedPercent, usedPercent.isFinite, usedPercent >= 0 else { return nil }
        return usedPercent
    }
}

public protocol ComposerUsageRepository: Sendable {
    func fetchContextUsage(for scope: ComposerUsageScope) async throws -> ComposerUsage?
    func fetchCompletionCheckUsage(for scope: ComposerUsageScope) async throws -> CompletionCheckUsage?
}

public protocol SessionCompactionPolicyRepository: Sendable {
    func updateCompactionPolicy(
        for scope: ComposerUsageScope,
        mode: SessionCompactionUpdateMode,
        thresholdPercent: Int?
    ) async throws
    func compactSessionNow(for scope: ComposerUsageScope) async throws
}

public struct ComposerOmittedModelsInfo: Hashable, Sendable {
    public static let unreadableReasonKo = "응답 형식을 읽지 못했어요"

    public let count: Int
    public let byProvider: [String: Int]
    public let unattributedCount: Int
    public let reason: String

    public init(
        count: Int,
        byProvider: [String: Int] = [:],
        unattributedCount: Int = 0,
        reason: String = Self.unreadableReasonKo
    ) {
        var normalizedByProvider: [String: Int] = [:]
        for (provider, value) in byProvider where value > 0 {
            let key = provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            if !key.isEmpty {
                normalizedByProvider[key, default: 0] += value
            }
        }
        let attributedSum = normalizedByProvider.values.reduce(0, +)
        let clampedUnattributed = max(0, unattributedCount)
        let derivedTotal = attributedSum + clampedUnattributed
        self.byProvider = normalizedByProvider
        self.unattributedCount = derivedTotal > 0 ? clampedUnattributed : max(0, count)
        self.count = max(max(0, count), derivedTotal)
        let cleanReason = reason.trimmingCharacters(in: .whitespacesAndNewlines)
        self.reason = cleanReason.isEmpty ? Self.unreadableReasonKo : cleanReason
    }

    public func count(
        forProvider provider: String,
        providers: ProviderDirectory = ProviderDirectory()
    ) -> Int {
        let targetKey = providers.key(for: provider)
        guard !targetKey.isEmpty else { return 0 }
        return byProvider.reduce(0) { partial, entry in
            providers.key(for: entry.key) == targetKey ? partial + entry.value : partial
        }
    }

    public func unrepresentedProviderCount(
        visibleProviders: Set<String>,
        providers: ProviderDirectory = ProviderDirectory()
    ) -> Int {
        byProvider.reduce(0) { partial, entry in
            let normalized = providers.key(for: entry.key)
            return (!normalized.isEmpty && !visibleProviders.contains(normalized)) ? partial + entry.value : partial
        }
    }

    public func noticeTextKo(
        forProvider provider: String? = nil,
        visibleProviders: Set<String> = [],
        providers: ProviderDirectory = ProviderDirectory(),
        allModelsDropped: Bool = false
    ) -> String? {
        guard count > 0 else { return nil }
        if allModelsDropped {
            return "표시할 수 있는 모델이 없어요 · 모델 \(count)개를 목록에서 제외했어요 · \(reason)"
        }
        if let provider {
            let attributed = count(forProvider: provider, providers: providers)
            let hiddenOthers = visibleProviders.isEmpty
                ? 0
                : unrepresentedProviderCount(visibleProviders: visibleProviders, providers: providers)
            var targets: [String] = []
            if attributed > 0 {
                targets.append("모델 \(attributed)개")
            }
            if unattributedCount > 0 {
                targets.append("제공자를 알 수 없는 모델 \(unattributedCount)개")
            }
            if hiddenOthers > 0 {
                targets.append("다른 제공자 모델 \(hiddenOthers)개")
            }
            guard !targets.isEmpty else { return nil }
            return "\(targets.joined(separator: ", "))를 목록에서 제외했어요 · \(reason)"
        }
        return "모델 \(count)개를 목록에서 제외했어요 · \(reason)"
    }
}

public struct ComposerModelCatalog: Hashable, Sendable {
    public let models: [ComposerModel]
    public let omitted: ComposerOmittedModelsInfo?
    public let discoveryByProvider: [String: ProviderModelDiscoveryStatus]

    public init(
        models: [ComposerModel],
        omitted: ComposerOmittedModelsInfo? = nil,
        discoveryByProvider: [String: ProviderModelDiscoveryStatus] = [:]
    ) {
        self.models = models
        if let omitted, omitted.count > 0 {
            self.omitted = omitted
        } else {
            self.omitted = nil
        }
        self.discoveryByProvider = discoveryByProvider.filter { $0.value.hasNotice }
    }
}
