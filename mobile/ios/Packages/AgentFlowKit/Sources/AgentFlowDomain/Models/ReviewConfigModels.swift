import Foundation

public enum ReviewConfigContract {
    public static let capabilityId = "af.parallel_review"
    public static let minRounds = 1
    public static let maxRounds = 3
    public static let defaultMaxRounds = 3
    public static let defaultAccountId = "default"
}

public enum ReviewFloor: String, Codable, Sendable, Equatable, CaseIterable, Identifiable {
    case single = "single"
    case crossProvider = "cross_provider"

    public var id: String { rawValue }

    public init(wire: String) {
        if wire.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "single" {
            self = .single
        } else {
            self = .crossProvider
        }
    }

    public var shortLabelKo: String {
        switch self {
        case .single: return "단일 하한"
        case .crossProvider: return "교차 제공자 하한"
        }
    }

    public var requiredApprovals: Int {
        switch self {
        case .single: return 1
        case .crossProvider: return 2
        }
    }
}

public enum ReviewSubscriptionTier: String, Sendable, Equatable {
    case zero
    case single
    case multi
}

public struct ReviewSubscriptionSummary: Sendable, Equatable {
    public let tier: ReviewSubscriptionTier
    public let label: String
    public let summary: String
    public let tone: StatusTone

    public init(tier: ReviewSubscriptionTier, label: String, summary: String, tone: StatusTone) {
        self.tier = tier
        self.label = label
        self.summary = summary
        self.tone = tone
    }
}

public enum ReviewLifecycleKind: String, Sendable, Equatable, Hashable {
    case quota5h
    case quotaWeekly
    case cancelled
    case authLost
    case failingOver
    case held
    case reauth
    case resume
    case unavailable
    case ready
}

public struct ReviewLifecycleBadge: Identifiable, Sendable, Equatable {
    public let id: String
    public let kind: ReviewLifecycleKind
    public let label: String
    public let detail: String?
    public let tone: StatusTone

    public init(
        id: String,
        kind: ReviewLifecycleKind,
        label: String,
        detail: String?,
        tone: StatusTone
    ) {
        self.id = id
        self.kind = kind
        self.label = label
        self.detail = detail
        self.tone = tone
    }
}

public struct FormattedReviewPolicyError: Sendable, Equatable {
    public let code: String
    public let title: String
    public let detail: String
    public let isConflict: Bool
    public let isKitTooOld: Bool
    public let isReadOnly: Bool

    public init(
        code: String,
        title: String,
        detail: String,
        isConflict: Bool,
        isKitTooOld: Bool,
        isReadOnly: Bool
    ) {
        self.code = code
        self.title = title
        self.detail = detail
        self.isConflict = isConflict
        self.isKitTooOld = isKitTooOld
        self.isReadOnly = isReadOnly
    }
}

public struct ReviewDeclaredSlot: Codable, Sendable, Equatable {
    public let provider: String
    public let model: String?
    public let effort: String?

    public init(provider: String, model: String? = nil, effort: String? = nil) {
        self.provider = provider
        self.model = model
        self.effort = effort
    }
}

public struct ReviewDeclaredConfig: Codable, Sendable, Equatable {
    public let slots: [ReviewDeclaredSlot]
    public let maxParallel: Int

    public init(slots: [ReviewDeclaredSlot] = [], maxParallel: Int = 1) {
        self.slots = slots
        self.maxParallel = max(1, maxParallel)
    }

    private enum CodingKeys: String, CodingKey {
        case slots
        case maxParallel
        case maxParallelSnake = "max_parallel"
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.slots = try container.decodeIfPresent([ReviewDeclaredSlot].self, forKey: .slots) ?? []
        let rawMax = try container.decodeIfPresent(Int.self, forKey: .maxParallel)
            ?? container.decodeIfPresent(Int.self, forKey: .maxParallelSnake)
            ?? 1
        self.maxParallel = max(1, rawMax)
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(slots, forKey: .slots)
        try container.encode(maxParallel, forKey: .maxParallel)
    }
}

public struct ReviewModelOption: Codable, Sendable, Equatable, Identifiable {
    public let id: String
    public let label: String?
    public let efforts: [String]
    public let defaultEffort: String?

    public init(
        id: String,
        label: String? = nil,
        efforts: [String] = [],
        defaultEffort: String? = nil
    ) {
        self.id = id
        self.label = label
        self.efforts = efforts
        self.defaultEffort = defaultEffort
    }

    public var displayLabel: String {
        if let label, !label.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return label
        }
        return id
    }

    private enum CodingKeys: String, CodingKey {
        case id, label, efforts, defaultEffort
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try container.decode(String.self, forKey: .id)
        self.label = try container.decodeIfPresent(String.self, forKey: .label)
        self.efforts = try container.decodeIfPresent([String].self, forKey: .efforts) ?? []
        self.defaultEffort = try container.decodeIfPresent(String.self, forKey: .defaultEffort)
    }
}

public struct ReviewPolicyCandidate: Codable, Sendable, Equatable {
    public let provider: String
    public let accountId: String
    public let model: String?
    public let effort: String?

    public init(
        provider: String,
        accountId: String,
        model: String? = nil,
        effort: String? = nil
    ) {
        self.provider = provider
        self.accountId = accountId
        let trimmedModel = model?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.model = trimmedModel?.isEmpty == false ? trimmedModel : nil
        let trimmedEffort = effort?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.effort = trimmedEffort?.isEmpty == false ? trimmedEffort : nil
    }

    private enum CodingKeys: String, CodingKey {
        case provider
        case accountIdSnake = "account_id"
        case accountId
        case model
        case effort
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.provider = try container.decode(String.self, forKey: .provider)
        let snake = try container.decodeIfPresent(String.self, forKey: .accountIdSnake)
        let camel = try container.decodeIfPresent(String.self, forKey: .accountId)
        let rawAccount = (snake ?? camel ?? ReviewConfigContract.defaultAccountId)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        self.accountId = rawAccount.isEmpty ? ReviewConfigContract.defaultAccountId : rawAccount
        let decodedModel = try container.decodeIfPresent(String.self, forKey: .model)?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        self.model = decodedModel?.isEmpty == false ? decodedModel : nil
        let decodedEffort = try container.decodeIfPresent(String.self, forKey: .effort)?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        self.effort = decodedEffort?.isEmpty == false ? decodedEffort : nil
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(provider.trimmingCharacters(in: .whitespacesAndNewlines), forKey: .provider)
        try container.encode(accountId.trimmingCharacters(in: .whitespacesAndNewlines), forKey: .accountIdSnake)
        if let model, !model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            try container.encode(model.trimmingCharacters(in: .whitespacesAndNewlines), forKey: .model)
        }
        if let effort, !effort.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            try container.encode(effort.trimmingCharacters(in: .whitespacesAndNewlines), forKey: .effort)
        }
    }
}

public struct ReviewPolicySlot: Codable, Sendable, Equatable, Identifiable {
    public let id: String
    public let primary: ReviewPolicyCandidate
    public let backups: [ReviewPolicyCandidate]

    public init(
        id: String,
        primary: ReviewPolicyCandidate,
        backups: [ReviewPolicyCandidate] = []
    ) {
        self.id = id
        self.primary = primary
        self.backups = backups
    }

    private enum CodingKeys: String, CodingKey {
        case id, primary, backups
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try container.decode(String.self, forKey: .id)
        self.primary = try container.decode(ReviewPolicyCandidate.self, forKey: .primary)
        self.backups = try container.decodeIfPresent([ReviewPolicyCandidate].self, forKey: .backups) ?? []
    }
}

public struct ReviewPolicy: Codable, Sendable, Equatable {
    public let revision: String?
    public let parallel: Bool
    public let maxRounds: Int
    public let slots: [ReviewPolicySlot]

    public init(
        revision: String? = nil,
        parallel: Bool = false,
        maxRounds: Int = ReviewConfigContract.defaultMaxRounds,
        slots: [ReviewPolicySlot]
    ) {
        let trimmedRevision = revision?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.revision = trimmedRevision?.isEmpty == false ? trimmedRevision : nil
        self.parallel = parallel
        self.maxRounds = maxRounds
        self.slots = slots
    }

    private enum CodingKeys: String, CodingKey {
        case revision
        case parallel
        case maxRoundsSnake = "max_rounds"
        case maxRounds
        case slots
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let rawRev = try container.decodeIfPresent(String.self, forKey: .revision)?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        self.revision = rawRev?.isEmpty == false ? rawRev : nil
        self.parallel = try container.decodeIfPresent(Bool.self, forKey: .parallel) ?? false
        self.maxRounds = try container.decodeIfPresent(Int.self, forKey: .maxRoundsSnake)
            ?? container.decodeIfPresent(Int.self, forKey: .maxRounds)
            ?? ReviewConfigContract.defaultMaxRounds
        self.slots = try container.decode([ReviewPolicySlot].self, forKey: .slots)
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        if let revision, !revision.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            try container.encode(revision.trimmingCharacters(in: .whitespacesAndNewlines), forKey: .revision)
        }
        try container.encode(parallel, forKey: .parallel)
        try container.encode(maxRounds, forKey: .maxRoundsSnake)
        try container.encode(slots, forKey: .slots)
    }
}

public struct StackReviewPolicySnapshot: Codable, Sendable, Equatable, Identifiable {
    public var id: String { stack }
    public let stack: String
    public let profile: String?
    public let policy: ReviewPolicy

    public init(stack: String, profile: String? = nil, policy: ReviewPolicy) {
        self.stack = stack
        self.profile = profile
        self.policy = policy
    }
}

public struct ReviewUnit: Codable, Sendable, Equatable, Identifiable {
    public var id: String { provider }
    public let provider: String
    public let pinned: Bool
    public let version: String?
    public let launcher: String?
    public let credential: String
    public let loggedIn: Bool?
    public let loginExpiresAt: String?
    public let disabled: Bool
    public let usable: Bool
    public let reason: String?
    public let supportsEffort: Bool
    public let accountCount: Int
    public let accountLabels: [String]
    public let accountIds: [String]?

    public init(
        provider: String,
        pinned: Bool = false,
        version: String? = nil,
        launcher: String? = nil,
        credential: String = "unknown",
        loggedIn: Bool? = nil,
        loginExpiresAt: String? = nil,
        disabled: Bool = false,
        usable: Bool = false,
        reason: String? = nil,
        supportsEffort: Bool = false,
        accountCount: Int = 0,
        accountLabels: [String] = [],
        accountIds: [String]? = nil
    ) {
        self.provider = provider
        self.pinned = pinned
        self.version = version
        self.launcher = launcher
        self.credential = credential
        self.loggedIn = loggedIn
        self.loginExpiresAt = loginExpiresAt
        self.disabled = disabled
        self.usable = usable
        self.reason = reason
        self.supportsEffort = supportsEffort
        self.accountCount = accountCount
        self.accountLabels = accountLabels
        self.accountIds = accountIds
    }

    private enum CodingKeys: String, CodingKey {
        case provider, pinned, version, launcher, credential, loggedIn, loginExpiresAt
        case disabled, usable, reason, supportsEffort, accountCount, accountLabels, accountIds
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.provider = try container.decode(String.self, forKey: .provider)
        self.pinned = try container.decodeIfPresent(Bool.self, forKey: .pinned) ?? false
        self.version = try container.decodeIfPresent(String.self, forKey: .version)
        self.launcher = try container.decodeIfPresent(String.self, forKey: .launcher)
        self.credential = try container.decodeIfPresent(String.self, forKey: .credential) ?? "unknown"
        self.loggedIn = try container.decodeIfPresent(Bool.self, forKey: .loggedIn)
        self.loginExpiresAt = try container.decodeIfPresent(String.self, forKey: .loginExpiresAt)
        self.disabled = try container.decodeIfPresent(Bool.self, forKey: .disabled) ?? false
        self.usable = try container.decodeIfPresent(Bool.self, forKey: .usable) ?? false
        self.reason = try container.decodeIfPresent(String.self, forKey: .reason)
        self.supportsEffort = try container.decodeIfPresent(Bool.self, forKey: .supportsEffort) ?? false
        self.accountCount = try container.decodeIfPresent(Int.self, forKey: .accountCount) ?? 0
        self.accountLabels = try container.decodeIfPresent([String].self, forKey: .accountLabels) ?? []
        self.accountIds = try container.decodeIfPresent([String].self, forKey: .accountIds)
    }
}

public struct ReviewStatus: Codable, Sendable, Equatable {
    public let projectId: String
    public let supportsReviewConfig: Bool
    public let supportsPolicyConfig: Bool
    public let degradedReason: String?
    public let kitCapabilities: [String]
    public let profile: String?
    public let backend: String?
    public let floor: String
    public let required: Int
    public let usableCount: Int
    public let legacyMaxSlotCap: Int?
    public let runnerMaxParallelCap: Int?
    public let maxParallelCap: Int
    public let recommendedMaxParallel: Int
    public let effectiveMaxParallel: Int?
    public let independentProviderCount: Int?
    public let minRoundsCap: Int?
    public let maxRoundsCap: Int?
    public let drift: String
    public let revision: String?
    public let policy: ReviewPolicy?
    public let hasExtendedPolicy: Bool
    public let policyParseError: String?
    public let stackPolicies: [StackReviewPolicySnapshot]
    public let stackConflict: Bool
    public let declared: ReviewDeclaredConfig
    public let units: [ReviewUnit]
    public let availableModels: [String: [ReviewModelOption]]
    public let supportsEffort: [String: Bool]
    public let checkedAt: String

    public init(
        projectId: String,
        supportsReviewConfig: Bool = false,
        supportsPolicyConfig: Bool = false,
        degradedReason: String? = nil,
        kitCapabilities: [String] = [],
        profile: String? = nil,
        backend: String? = nil,
        floor: String = ReviewFloor.crossProvider.rawValue,
        required: Int = 2,
        usableCount: Int = 0,
        legacyMaxSlotCap: Int? = nil,
        runnerMaxParallelCap: Int? = nil,
        maxParallelCap: Int = 2,
        recommendedMaxParallel: Int = 1,
        effectiveMaxParallel: Int? = nil,
        independentProviderCount: Int? = nil,
        minRoundsCap: Int? = nil,
        maxRoundsCap: Int? = nil,
        drift: String = "none",
        revision: String? = nil,
        policy: ReviewPolicy? = nil,
        hasExtendedPolicy: Bool = false,
        policyParseError: String? = nil,
        stackPolicies: [StackReviewPolicySnapshot] = [],
        stackConflict: Bool = false,
        declared: ReviewDeclaredConfig = ReviewDeclaredConfig(),
        units: [ReviewUnit] = [],
        availableModels: [String: [ReviewModelOption]] = [:],
        supportsEffort: [String: Bool] = [:],
        checkedAt: String = ""
    ) {
        self.projectId = projectId
        self.supportsReviewConfig = supportsReviewConfig
        self.supportsPolicyConfig = supportsPolicyConfig
        self.degradedReason = degradedReason
        self.kitCapabilities = kitCapabilities
        self.profile = profile
        self.backend = backend
        self.floor = floor
        self.required = required
        self.usableCount = usableCount
        self.legacyMaxSlotCap = legacyMaxSlotCap
        self.runnerMaxParallelCap = runnerMaxParallelCap
        self.maxParallelCap = maxParallelCap
        self.recommendedMaxParallel = recommendedMaxParallel
        self.effectiveMaxParallel = effectiveMaxParallel
        self.independentProviderCount = independentProviderCount
        self.minRoundsCap = minRoundsCap
        self.maxRoundsCap = maxRoundsCap
        self.drift = drift
        self.revision = revision
        self.policy = policy
        self.hasExtendedPolicy = hasExtendedPolicy
        self.policyParseError = policyParseError
        self.stackPolicies = stackPolicies
        self.stackConflict = stackConflict
        self.declared = declared
        self.units = units
        self.availableModels = availableModels
        self.supportsEffort = supportsEffort
        self.checkedAt = checkedAt
    }

    private enum CodingKeys: String, CodingKey {
        case projectId, supportsReviewConfig, supportsPolicyConfig, degradedReason, kitCapabilities
        case profile, backend, floor, required, usableCount, legacyMaxSlotCap, runnerMaxParallelCap
        case maxParallelCap, recommendedMaxParallel, effectiveMaxParallel, independentProviderCount
        case minRoundsCap, maxRoundsCap, drift, revision, policy, hasExtendedPolicy, policyParseError
        case stackPolicies, stackConflict, declared, units, availableModels, supportsEffort, checkedAt
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.projectId = try container.decode(String.self, forKey: .projectId)
        self.supportsReviewConfig = try container.decodeIfPresent(Bool.self, forKey: .supportsReviewConfig) ?? false
        self.supportsPolicyConfig = try container.decodeIfPresent(Bool.self, forKey: .supportsPolicyConfig) ?? false
        self.degradedReason = try container.decodeIfPresent(String.self, forKey: .degradedReason)
        self.kitCapabilities = try container.decodeIfPresent([String].self, forKey: .kitCapabilities) ?? []
        self.profile = try container.decodeIfPresent(String.self, forKey: .profile)
        self.backend = try container.decodeIfPresent(String.self, forKey: .backend)
        self.floor = try container.decodeIfPresent(String.self, forKey: .floor) ?? ReviewFloor.crossProvider.rawValue
        self.required = try container.decodeIfPresent(Int.self, forKey: .required) ?? 2
        self.usableCount = try container.decodeIfPresent(Int.self, forKey: .usableCount) ?? 0
        self.legacyMaxSlotCap = try container.decodeIfPresent(Int.self, forKey: .legacyMaxSlotCap)
        self.runnerMaxParallelCap = try container.decodeIfPresent(Int.self, forKey: .runnerMaxParallelCap)
        self.maxParallelCap = try container.decodeIfPresent(Int.self, forKey: .maxParallelCap) ?? 2
        self.recommendedMaxParallel = try container.decodeIfPresent(Int.self, forKey: .recommendedMaxParallel) ?? 1
        self.effectiveMaxParallel = try container.decodeIfPresent(Int.self, forKey: .effectiveMaxParallel)
        self.independentProviderCount = try container.decodeIfPresent(Int.self, forKey: .independentProviderCount)
        self.minRoundsCap = try container.decodeIfPresent(Int.self, forKey: .minRoundsCap)
        self.maxRoundsCap = try container.decodeIfPresent(Int.self, forKey: .maxRoundsCap)
        self.drift = try container.decodeIfPresent(String.self, forKey: .drift) ?? "none"
        self.revision = try container.decodeIfPresent(String.self, forKey: .revision)
        self.policy = try container.decodeIfPresent(ReviewPolicy.self, forKey: .policy)
        self.hasExtendedPolicy = try container.decodeIfPresent(Bool.self, forKey: .hasExtendedPolicy) ?? false
        self.policyParseError = try container.decodeIfPresent(String.self, forKey: .policyParseError)
        self.stackPolicies = try container.decodeIfPresent([StackReviewPolicySnapshot].self, forKey: .stackPolicies) ?? []
        self.stackConflict = try container.decodeIfPresent(Bool.self, forKey: .stackConflict) ?? false
        self.declared = try container.decodeIfPresent(ReviewDeclaredConfig.self, forKey: .declared) ?? ReviewDeclaredConfig()
        self.units = try container.decodeIfPresent([ReviewUnit].self, forKey: .units) ?? []
        self.availableModels = try container.decodeIfPresent([String: [ReviewModelOption]].self, forKey: .availableModels) ?? [:]
        self.supportsEffort = try container.decodeIfPresent([String: Bool].self, forKey: .supportsEffort) ?? [:]
        self.checkedAt = try container.decodeIfPresent(String.self, forKey: .checkedAt) ?? ""
    }

    public var parsedFloor: ReviewFloor { ReviewFloor(wire: floor) }
    public var resolvedEffectiveMaxParallel: Int { max(1, effectiveMaxParallel ?? declared.maxParallel) }
    public var resolvedRunnerMaxParallelCap: Int { max(1, runnerMaxParallelCap ?? maxParallelCap) }
    public var resolvedIndependentProviderCount: Int { max(0, independentProviderCount ?? 0) }
    public var resolvedMinRounds: Int { max(1, minRoundsCap ?? ReviewConfigContract.minRounds) }
    public var resolvedMaxRounds: Int { max(resolvedMinRounds, maxRoundsCap ?? ReviewConfigContract.maxRounds) }

    public var usableAccountTotal: Int {
        units.filter(\.usable).reduce(0) { sum, unit in
            if let ids = unit.accountIds {
                return sum + ids.count
            }
            return sum + max(unit.accountCount, 1)
        }
    }
}

public struct UpdateReviewPolicyRequest: Encodable, Sendable, Equatable {
    public let projectId: String
    public let revision: String?
    public let policy: ReviewPolicy

    public init(projectId: String, revision: String? = nil, policy: ReviewPolicy) {
        self.projectId = projectId
        let trimmed = revision?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.revision = trimmed?.isEmpty == false ? trimmed : nil
        self.policy = policy
    }

    private enum CodingKeys: String, CodingKey {
        case projectId, revision, policy
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(projectId, forKey: .projectId)
        if let revision, !revision.isEmpty {
            try container.encode(revision, forKey: .revision)
        }
        try container.encode(policy, forKey: .policy)
    }
}

public struct UpdateReviewFloorRequest: Encodable, Sendable, Equatable {
    public let projectId: String
    public let floor: ReviewFloor
    public let confirm: Bool

    public init(projectId: String, floor: ReviewFloor, confirm: Bool = true) {
        self.projectId = projectId
        self.floor = floor
        self.confirm = confirm
    }
}

public struct ReviewMutationResponse: Decodable, Sendable, Equatable {
    public let ok: Bool
    public let status: ReviewStatus

    public init(ok: Bool, status: ReviewStatus) {
        self.ok = ok
        self.status = status
    }
}

public struct ReviewProjectOption: Identifiable, Sendable, Equatable {
    public let id: String
    public let name: String
    public let held: Bool

    public init(id: String, name: String, held: Bool = false) {
        self.id = id
        self.name = name
        self.held = held
    }
}

public struct ReviewRateLimitWindow: Sendable, Equatable {
    public let provider: String
    public let accountId: String?
    public let windowId: String
    public let status: String
    public let usedPercent: Double?
    public let resetsAt: String?
    public let stale: Bool

    public init(
        provider: String,
        accountId: String? = nil,
        windowId: String,
        status: String,
        usedPercent: Double? = nil,
        resetsAt: String? = nil,
        stale: Bool = false
    ) {
        self.provider = provider
        self.accountId = accountId
        self.windowId = windowId
        self.status = status
        self.usedPercent = usedPercent
        self.resetsAt = resetsAt
        self.stale = stale
    }
}

public struct ReviewAccountRecord: Identifiable, Sendable, Equatable {
    public let id: String
    public let providerKind: String
    public let label: String
    public let enabled: Bool
    public let archivedAt: String?
    public let authState: String?
    public let quotaWindows: [ReviewRateLimitWindow]

    public init(
        id: String,
        providerKind: String,
        label: String,
        enabled: Bool = true,
        archivedAt: String? = nil,
        authState: String? = nil,
        quotaWindows: [ReviewRateLimitWindow] = []
    ) {
        self.id = id
        self.providerKind = providerKind
        self.label = label
        self.enabled = enabled
        self.archivedAt = archivedAt
        self.authState = authState
        self.quotaWindows = quotaWindows
    }
}

public struct ReviewRunSlotSignal: Sendable, Equatable {
    public let reviewer: String
    public let verdict: String?

    public init(reviewer: String, verdict: String? = nil) {
        self.reviewer = reviewer
        self.verdict = verdict
    }
}

public struct ReviewWorkspaceContext: Sendable, Equatable {
    public let parallelReviewAvailable: Bool
    public let projects: [ReviewProjectOption]
    public let globalHeld: Bool
    public let accounts: [ReviewAccountRecord]
    public let rateWindows: [ReviewRateLimitWindow]
    public let activeRunSlotsByProject: [String: [ReviewRunSlotSignal]]

    public init(
        parallelReviewAvailable: Bool = false,
        projects: [ReviewProjectOption] = [],
        globalHeld: Bool = false,
        accounts: [ReviewAccountRecord] = [],
        rateWindows: [ReviewRateLimitWindow] = [],
        activeRunSlotsByProject: [String: [ReviewRunSlotSignal]] = [:]
    ) {
        self.parallelReviewAvailable = parallelReviewAvailable
        self.projects = projects
        self.globalHeld = globalHeld
        self.accounts = accounts
        self.rateWindows = rateWindows
        self.activeRunSlotsByProject = activeRunSlotsByProject
    }

    public func isProjectHeld(_ projectId: String) -> Bool {
        if globalHeld { return true }
        return projects.first(where: { $0.id == projectId })?.held == true
    }

    public func activeRunSlots(for projectId: String) -> [ReviewRunSlotSignal] {
        activeRunSlotsByProject[projectId] ?? []
    }
}

public struct ReviewAccountOption: Identifiable, Sendable, Equatable {
    public let id: String
    public let label: String

    public init(id: String, label: String) {
        self.id = id
        self.label = label
    }
}

public struct ReviewPolicyDraft: Sendable, Equatable {
    public var revision: String?
    public var parallel: Bool
    public var maxRounds: Int
    public var slots: [ReviewPolicySlot]

    public init(
        revision: String?,
        parallel: Bool,
        maxRounds: Int,
        slots: [ReviewPolicySlot]
    ) {
        self.revision = revision
        self.parallel = parallel
        self.maxRounds = maxRounds
        self.slots = slots
    }
}

public protocol ReviewConfigClientProtocol: Sendable {
    func loadWorkspaceContext() async throws -> ReviewWorkspaceContext
    func fetchReviewStatus(projectId: String, refresh: Bool) async throws -> ReviewStatus
    func updateReviewConfig(_ request: UpdateReviewPolicyRequest) async throws -> ReviewMutationResponse
    func setReviewFloor(_ request: UpdateReviewFloorRequest) async throws -> ReviewMutationResponse
}

public enum ReviewPolicyLogic {
    public static func unitAccountOptions(
        unit: ReviewUnit?,
        accounts: [ReviewAccountRecord],
        providers: ProviderDirectory = ProviderDirectory()
    ) -> [ReviewAccountOption] {
        guard let unit else {
            return [ReviewAccountOption(id: ReviewConfigContract.defaultAccountId, label: ReviewConfigContract.defaultAccountId)]
        }
        let providerKey = providers.key(for: unit.provider)
        var labelById: [String: String] = [:]
        var orderedDbIds: [String] = []
        for account in accounts {
            guard providers.key(for: account.providerKind) == providerKey,
                  account.enabled,
                  account.archivedAt == nil else { continue }
            if labelById[account.id] == nil {
                orderedDbIds.append(account.id)
            }
            labelById[account.id] = account.label.isEmpty ? account.id : account.label
        }
        if let explicitIds = unit.accountIds {
            return explicitIds.enumerated().map { index, id in
                let fallbackLabel = index < unit.accountLabels.count ? unit.accountLabels[index] : id
                return ReviewAccountOption(id: id, label: labelById[id] ?? fallbackLabel)
            }
        }
        if !orderedDbIds.isEmpty {
            return orderedDbIds.map { id in
                ReviewAccountOption(id: id, label: labelById[id] ?? id)
            }
        }
        let fallback = unit.accountLabels.first ?? ReviewConfigContract.defaultAccountId
        return [ReviewAccountOption(id: ReviewConfigContract.defaultAccountId, label: fallback)]
    }

    public static func models(
        for provider: String,
        in status: ReviewStatus,
        providers: ProviderDirectory = ProviderDirectory()
    ) -> [ReviewModelOption] {
        let key = providers.key(for: provider)
        return status.availableModels[key] ?? status.availableModels[provider] ?? []
    }

    public static func efforts(
        for provider: String,
        modelId: String?,
        in status: ReviewStatus,
        providers: ProviderDirectory = ProviderDirectory()
    ) -> [String] {
        let key = providers.key(for: provider)
        let supported = status.supportsEffort[key] ?? status.supportsEffort[provider] ?? false
        guard supported else { return [] }
        let providerModels = models(for: key, in: status, providers: providers)
        let matched: ReviewModelOption? = {
            if let modelId, !modelId.isEmpty {
                return providerModels.first(where: { $0.id == modelId })
            }
            return providerModels.first
        }()
        if let matched {
            return matched.efforts
        }
        return ["low", "medium", "high"]
    }

    public static func defaultCandidate(
        for provider: String,
        status: ReviewStatus,
        accounts: [ReviewAccountRecord],
        preferredAccountId: String? = nil,
        providers: ProviderDirectory = ProviderDirectory()
    ) -> ReviewPolicyCandidate {
        let normalized = providers.key(for: provider)
        let unit = status.units.first(where: { providers.key(for: $0.provider) == normalized })
        let options = unitAccountOptions(unit: unit, accounts: accounts, providers: providers)
        let explicitEmptyAllowlist = unit?.accountIds != nil && unit?.accountIds?.isEmpty == true
        let accountId: String = {
            if let preferred = preferredAccountId, options.contains(where: { $0.id == preferred }) {
                return preferred
            }
            if let first = options.first?.id {
                return first
            }
            return explicitEmptyAllowlist ? "" : ReviewConfigContract.defaultAccountId
        }()
        let providerModels = models(for: provider, in: status, providers: providers)
        let firstModel = providerModels.first
        let validEfforts = efforts(for: provider, modelId: firstModel?.id, in: status, providers: providers)
        let defaultEffort: String? = {
            guard let candidate = firstModel?.defaultEffort, validEfforts.contains(candidate) else { return nil }
            return candidate
        }()
        return ReviewPolicyCandidate(
            provider: unit?.provider ?? provider,
            accountId: accountId,
            model: firstModel?.id,
            effort: defaultEffort
        )
    }

    public static func draft(
        from status: ReviewStatus,
        accounts: [ReviewAccountRecord] = [],
        providers: ProviderDirectory = ProviderDirectory()
    ) -> ReviewPolicyDraft {
        let minCap = status.resolvedMinRounds
        let maxCap = status.resolvedMaxRounds
        func clampRounds(_ value: Int) -> Int {
            max(minCap, min(maxCap, value))
        }
        if let policy = status.policy, !policy.slots.isEmpty {
            return ReviewPolicyDraft(
                revision: status.revision ?? policy.revision,
                parallel: policy.parallel,
                maxRounds: clampRounds(policy.maxRounds),
                slots: policy.slots
            )
        }
        if !status.declared.slots.isEmpty {
            let slots: [ReviewPolicySlot] = status.declared.slots.enumerated().map { idx, declared in
                let unit = status.units.first(where: {
                    providers.key(for: $0.provider) == providers.key(for: declared.provider)
                })
                let options = unitAccountOptions(unit: unit, accounts: accounts, providers: providers)
                let explicitEmpty = unit?.accountIds != nil && unit?.accountIds?.isEmpty == true
                let accountId = options.first?.id ?? (explicitEmpty ? "" : ReviewConfigContract.defaultAccountId)
                return ReviewPolicySlot(
                    id: "slot-\(idx + 1)",
                    primary: ReviewPolicyCandidate(
                        provider: declared.provider,
                        accountId: accountId,
                        model: declared.model,
                        effort: declared.effort
                    ),
                    backups: []
                )
            }
            return ReviewPolicyDraft(
                revision: status.revision,
                parallel: status.declared.maxParallel > 1,
                maxRounds: clampRounds(ReviewConfigContract.defaultMaxRounds),
                slots: slots
            )
        }
        let firstSlot = defaultProviderForNewSlot(status: status, existingSlots: [], providers: providers).map { provider in
            ReviewPolicySlot(
                id: "slot-1",
                primary: defaultCandidate(for: provider, status: status, accounts: accounts, providers: providers),
                backups: []
            )
        }
        return ReviewPolicyDraft(
            revision: status.revision,
            parallel: false,
            maxRounds: clampRounds(ReviewConfigContract.defaultMaxRounds),
            slots: firstSlot.map { [$0] } ?? []
        )
    }

    public static func accountBlockers(
        draft: ReviewPolicyDraft,
        status: ReviewStatus,
        providers: ProviderDirectory = ProviderDirectory()
    ) -> [String] {
        var blockers: [String] = []
        func inspect(label: String, candidate: ReviewPolicyCandidate) {
            let normalized = providers.key(for: candidate.provider)
            let unit = status.units.first(where: { providers.key(for: $0.provider) == normalized })
            let explicitEmpty = unit?.accountIds != nil && unit?.accountIds?.isEmpty == true
            if explicitEmpty || candidate.accountId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                blockers.append("\(label) (\(candidate.provider))")
            }
        }
        for slot in draft.slots {
            inspect(label: slot.id, candidate: slot.primary)
            for (index, backup) in slot.backups.enumerated() {
                inspect(label: "\(slot.id) 대체 #\(index + 1)", candidate: backup)
            }
        }
        return blockers
    }

    public static func buildUpdatePayload(
        projectId: String,
        draft: ReviewPolicyDraft
    ) -> UpdateReviewPolicyRequest {
        let revision = draft.revision?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedRevision = revision?.isEmpty == false ? revision : nil
        let slots = draft.slots.map { slot in
            ReviewPolicySlot(
                id: slot.id.trimmingCharacters(in: .whitespacesAndNewlines),
                primary: cleanCandidate(slot.primary),
                backups: slot.backups.map(cleanCandidate)
            )
        }
        let policy = ReviewPolicy(
            revision: resolvedRevision,
            parallel: draft.parallel,
            maxRounds: draft.maxRounds,
            slots: slots
        )
        return UpdateReviewPolicyRequest(
            projectId: projectId,
            revision: resolvedRevision,
            policy: policy
        )
    }

    public static func addReviewerSlot(
        to draft: ReviewPolicyDraft,
        status: ReviewStatus,
        accounts: [ReviewAccountRecord],
        providers: ProviderDirectory = ProviderDirectory()
    ) -> ReviewPolicyDraft {
        guard let provider = defaultProviderForNewSlot(
            status: status, existingSlots: draft.slots, providers: providers
        ) else {
            return draft
        }
        let normalized = providers.key(for: provider)
        let unit = status.units.first(where: { providers.key(for: $0.provider) == normalized })
        let options = unitAccountOptions(unit: unit, accounts: accounts, providers: providers)
        let usedKeys = Set(draft.slots.map {
            "\(providers.key(for: $0.primary.provider)):\($0.primary.accountId)"
        })
        let unusedAccount = options.first(where: { !usedKeys.contains("\(normalized):\($0.id)") })
        let primary = defaultCandidate(
            for: provider,
            status: status,
            accounts: accounts,
            preferredAccountId: unusedAccount?.id,
            providers: providers
        )
        var next = draft
        next.slots.append(
            ReviewPolicySlot(
                id: nextSlotId(existingSlots: draft.slots),
                primary: primary,
                backups: []
            )
        )
        return next
    }

    public static func removeReviewerSlot(
        from draft: ReviewPolicyDraft,
        at index: Int
    ) -> ReviewPolicyDraft {
        guard draft.slots.count > 1, draft.slots.indices.contains(index) else { return draft }
        var next = draft
        next.slots.remove(at: index)
        return next
    }

    public static func updateSlotPrimary(
        in draft: ReviewPolicyDraft,
        at slotIndex: Int,
        provider: String? = nil,
        accountId: String? = nil,
        model: String?? = nil,
        effort: String?? = nil,
        status: ReviewStatus,
        accounts: [ReviewAccountRecord],
        providers: ProviderDirectory = ProviderDirectory()
    ) -> ReviewPolicyDraft {
        guard draft.slots.indices.contains(slotIndex) else { return draft }
        var next = draft
        let currentSlot = next.slots[slotIndex]
        let updatedPrimary = patchCandidate(
            current: currentSlot.primary,
            provider: provider,
            accountId: accountId,
            model: model,
            effort: effort,
            status: status,
            accounts: accounts,
            providers: providers
        )
        next.slots[slotIndex] = ReviewPolicySlot(
            id: currentSlot.id,
            primary: updatedPrimary,
            backups: currentSlot.backups
        )
        return next
    }

    public static func addSlotBackup(
        to draft: ReviewPolicyDraft,
        slotIndex: Int,
        status: ReviewStatus,
        accounts: [ReviewAccountRecord],
        providers: ProviderDirectory = ProviderDirectory()
    ) -> ReviewPolicyDraft {
        guard draft.slots.indices.contains(slotIndex) else { return draft }
        let target = draft.slots[slotIndex]
        var existingKeys = Set<String>([
            "\(providers.key(for: target.primary.provider)):\(target.primary.accountId)"
        ])
        for backup in target.backups {
            existingKeys.insert("\(providers.key(for: backup.provider)):\(backup.accountId)")
        }
        let usable = status.units.filter(\.usable)
        let pool = usable.isEmpty ? status.units : usable
        var chosen: ReviewPolicyCandidate?
        for unit in pool {
            for option in unitAccountOptions(unit: unit, accounts: accounts, providers: providers) {
                let key = "\(providers.key(for: unit.provider)):\(option.id)"
                if !existingKeys.contains(key) {
                    chosen = defaultCandidate(
                        for: unit.provider,
                        status: status,
                        accounts: accounts,
                        preferredAccountId: option.id,
                        providers: providers
                    )
                    break
                }
            }
            if chosen != nil { break }
        }
        let resolvedBackup = chosen ?? defaultCandidate(
            for: pool.first?.provider ?? target.primary.provider,
            status: status,
            accounts: accounts,
            providers: providers
        )
        var next = draft
        var backups = target.backups
        backups.append(resolvedBackup)
        next.slots[slotIndex] = ReviewPolicySlot(id: target.id, primary: target.primary, backups: backups)
        return next
    }

    public static func updateSlotBackup(
        in draft: ReviewPolicyDraft,
        slotIndex: Int,
        backupIndex: Int,
        provider: String? = nil,
        accountId: String? = nil,
        model: String?? = nil,
        effort: String?? = nil,
        status: ReviewStatus,
        accounts: [ReviewAccountRecord],
        providers: ProviderDirectory = ProviderDirectory()
    ) -> ReviewPolicyDraft {
        guard draft.slots.indices.contains(slotIndex),
              draft.slots[slotIndex].backups.indices.contains(backupIndex) else { return draft }
        var next = draft
        let target = next.slots[slotIndex]
        var backups = target.backups
        backups[backupIndex] = patchCandidate(
            current: backups[backupIndex],
            provider: provider,
            accountId: accountId,
            model: model,
            effort: effort,
            status: status,
            accounts: accounts,
            providers: providers
        )
        next.slots[slotIndex] = ReviewPolicySlot(id: target.id, primary: target.primary, backups: backups)
        return next
    }

    public static func moveSlotBackup(
        in draft: ReviewPolicyDraft,
        slotIndex: Int,
        backupIndex: Int,
        delta: Int
    ) -> ReviewPolicyDraft {
        guard draft.slots.indices.contains(slotIndex) else { return draft }
        let target = draft.slots[slotIndex]
        let swapIndex = backupIndex + delta
        guard target.backups.indices.contains(backupIndex),
              target.backups.indices.contains(swapIndex) else { return draft }
        var backups = target.backups
        backups.swapAt(backupIndex, swapIndex)
        var next = draft
        next.slots[slotIndex] = ReviewPolicySlot(id: target.id, primary: target.primary, backups: backups)
        return next
    }

    public static func removeSlotBackup(
        from draft: ReviewPolicyDraft,
        slotIndex: Int,
        backupIndex: Int
    ) -> ReviewPolicyDraft {
        guard draft.slots.indices.contains(slotIndex),
              draft.slots[slotIndex].backups.indices.contains(backupIndex) else { return draft }
        var next = draft
        let target = next.slots[slotIndex]
        var backups = target.backups
        backups.remove(at: backupIndex)
        next.slots[slotIndex] = ReviewPolicySlot(id: target.id, primary: target.primary, backups: backups)
        return next
    }

    public static func subscriptionSummary(usableAccountCount: Int) -> ReviewSubscriptionSummary {
        if usableAccountCount <= 0 {
            return ReviewSubscriptionSummary(
                tier: .zero,
                label: "구독 0개",
                summary: "사용 가능한 리뷰어 구독이 없습니다. 프로바이더 계정을 연결한 뒤 리뷰 정책을 저장하세요.",
                tone: .failed
            )
        }
        if usableAccountCount == 1 {
            return ReviewSubscriptionSummary(
                tier: .single,
                label: "단일 구독 (1개)",
                summary: "단일 구독으로 순차 또는 단일 슬롯 리뷰를 구성할 수 있습니다. 단일 슬롯의 실제 동시성은 항상 1입니다.",
                tone: .needs
            )
        }
        return ReviewSubscriptionSummary(
            tier: .multi,
            label: "복수 구독 (\(usableAccountCount)개)",
            summary: "복수 구독을 슬롯별 주 후보와 명시적 대체 후보로 배치해 병렬 리뷰를 실행할 수 있습니다.",
            tone: .done
        )
    }

    public static func lockReasons(status: ReviewStatus) -> [String] {
        var reasons: [String] = []
        if !status.supportsPolicyConfig {
            reasons.append("프로젝트 kit가 afdesk/9 확장 정책을 지원하지 않아 저장이 잠겨 있습니다.")
        }
        if status.usableCount == 0 {
            reasons.append("사용 가능한 리뷰어 구독이 0개이므로 병렬 전환과 실행이 제한됩니다.")
        }
        if status.stackConflict {
            reasons.append("스택별 리뷰 정책이 서로 달라 통합 저장 전까지 af start가 거부됩니다.")
        }
        if let parseError = status.policyParseError, !parseError.isEmpty {
            reasons.append("정책 해석 오류: \(parseError)")
        }
        if let degraded = status.degradedReason, !degraded.isEmpty {
            reasons.append("축소 상태 사유: \(degraded)")
        }
        return reasons
    }

    public static func classifyUnitLifecycleBadges(
        unit: ReviewUnit,
        accounts: [ReviewAccountRecord],
        windows: [ReviewRateLimitWindow],
        projectHeld: Bool,
        activeRunSlots: [ReviewRunSlotSignal],
        providers: ProviderDirectory = ProviderDirectory()
    ) -> [ReviewLifecycleBadge] {
        let providerKey = providers.key(for: unit.provider)
        var badges: [ReviewLifecycleBadge] = []
        var seenKinds: Set<ReviewLifecycleKind> = []

        let matchingAccounts = accounts.filter {
            providers.key(for: $0.providerKind) == providerKey
        }
        let matchingWindows = windows.filter {
            providers.key(for: $0.provider) == providerKey
        } + matchingAccounts.flatMap(\.quotaWindows)

        for window in matchingWindows {
            if let badge = classifyWindowLimit(provider: unit.provider, window: window),
               !seenKinds.contains(badge.kind) {
                seenKinds.insert(badge.kind)
                badges.append(badge)
            }
        }

        let authErrorStates: Set<String> = ["not_connected", "needs_login", "missing_key", "error"]
        let hasAuthLost = unit.loggedIn == false
            || unit.reason == "logged_out"
            || unit.reason == "no_credential"
            || matchingAccounts.contains(where: { account in
                guard let state = account.authState else { return false }
                return authErrorStates.contains(state)
            })
        let hasReauth = matchingAccounts.contains(where: { $0.authState == "expiring" })
        let hasCancelled = matchingAccounts.contains(where: { $0.archivedAt != nil || !$0.enabled })

        if hasCancelled {
            seenKinds.insert(.cancelled)
            badges.append(
                ReviewLifecycleBadge(
                    id: "\(unit.provider)-cancelled",
                    kind: .cancelled,
                    label: "취소·비활성 계정",
                    detail: "비활성화되었거나 해제된 계정으로 이전 응답은 채택되지 않습니다.",
                    tone: .idle
                )
            )
        }
        if hasAuthLost {
            seenKinds.insert(.authLost)
            let reasonSuffix = unit.reason.flatMap { raw in
                let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
                return trimmed.isEmpty ? nil : " (\(trimmed))"
            } ?? ""
            badges.append(
                ReviewLifecycleBadge(
                    id: "\(unit.provider)-auth_lost",
                    kind: .authLost,
                    label: "권한 상실",
                    detail: "인증이 해제되었거나 로그인 확인이 필요합니다. 재인증 후 새 시도로만 채택됩니다.\(reasonSuffix)",
                    tone: .failed
                )
            )
        } else if hasReauth {
            seenKinds.insert(.reauth)
            badges.append(
                ReviewLifecycleBadge(
                    id: "\(unit.provider)-reauth",
                    kind: .reauth,
                    label: "재인증 필요",
                    detail: "로그인 만료가 임박해 재인증이 필요합니다.",
                    tone: .needs
                )
            )
        }

        for slot in activeRunSlots {
            guard providers.key(for: slot.reviewer) == providerKey else { continue }
            let verdict = (slot.verdict ?? "").lowercased()
            if verdict.contains("fallback") || verdict.contains("failover") {
                if !seenKinds.contains(.failingOver) {
                    seenKinds.insert(.failingOver)
                    badges.append(
                        ReviewLifecycleBadge(
                            id: "\(unit.provider)-failing_over",
                            kind: .failingOver,
                            label: "대체 중",
                            detail: "지정된 대체 후보 순서대로 새 시도를 진행 중입니다.",
                            tone: .running
                        )
                    )
                }
            } else if verdict.contains("cancel") {
                if !seenKinds.contains(.cancelled) {
                    seenKinds.insert(.cancelled)
                    badges.append(
                        ReviewLifecycleBadge(
                            id: "\(unit.provider)-cancelled_attempt",
                            kind: .cancelled,
                            label: "시도 취소됨",
                            detail: "취소된 시도는 승인으로 집계되지 않습니다.",
                            tone: .idle
                        )
                    )
                }
            } else if verdict.contains("hold") || verdict.contains("wait") {
                if !seenKinds.contains(.held) {
                    seenKinds.insert(.held)
                    badges.append(
                        ReviewLifecycleBadge(
                            id: "\(unit.provider)-held_slot",
                            kind: .held,
                            label: "보류 중",
                            detail: "한도 확인 또는 대체 후보 대기로 보류 상태입니다.",
                            tone: .needs
                        )
                    )
                }
            }
        }

        if projectHeld && !seenKinds.contains(.held) {
            seenKinds.insert(.held)
            badges.append(
                ReviewLifecycleBadge(
                    id: "\(unit.provider)-held_project",
                    kind: .held,
                    label: "보류",
                    detail: "프로젝트 또는 전체 보류 상태에서는 새 리뷰 시도를 시작하지 않습니다.",
                    tone: .refusal
                )
            )
        }

        if badges.isEmpty && unit.usable {
            badges.append(
                ReviewLifecycleBadge(
                    id: "\(unit.provider)-resume",
                    kind: .resume,
                    label: "재개·실행 가능",
                    detail: "소유자 계정과 샌드박스 조건이 확인되어 바로 검토할 수 있습니다.",
                    tone: .done
                )
            )
        } else if !unit.usable {
            let trimmedReason = unit.reason?.trimmingCharacters(in: .whitespacesAndNewlines)
            let hasExplicitNonAuthReason = trimmedReason.map { !$0.isEmpty && $0 != "logged_out" && $0 != "no_credential" } ?? false
            if badges.isEmpty || hasExplicitNonAuthReason {
                let reasonKey = (trimmedReason?.isEmpty == false ? trimmedReason : nil) ?? (unit.disabled ? "disabled" : "unknown")
                let detail: String = {
                    switch reasonKey {
                    case "disabled": return "설정에서 비활성화된 프로바이더입니다. (\(reasonKey))"
                    case "not_pinned": return "프로젝트 kit에 고정(pinned)되지 않아 리뷰어로 실행할 수 없습니다. (\(reasonKey))"
                    case "no_launcher": return "프로바이더 실행기(CLI)가 확인되지 않았습니다. (\(reasonKey))"
                    case "no_backend": return "샌드박스 실행 백엔드가 준비되지 않았습니다. (\(reasonKey))"
                    case "unknown": return "프로바이더 실행 가능 여부를 확인할 수 없습니다. (\(reasonKey))"
                    default: return "리뷰어 실행 조건 미충족 (\(reasonKey))."
                    }
                }()
                badges.append(
                    ReviewLifecycleBadge(
                        id: "\(unit.provider)-unavailable",
                        kind: .unavailable,
                        label: "사용 불가",
                        detail: detail,
                        tone: .idle
                    )
                )
            }
        }

        return badges
    }

    public static func formatError(_ error: Error) -> FormattedReviewPolicyError {
        let code: String
        let rawMessage: String
        if let domain = error as? DomainError {
            switch domain {
            case .serverRefused(let refusedCode, let message):
                code = refusedCode
                rawMessage = message
            case .unauthorized:
                code = "unauthorized"
                rawMessage = domain.userFacingMessageKo
            case .noActiveProfile:
                code = "no_active_profile"
                rawMessage = domain.userFacingMessageKo
            case .invalidInput(let message):
                code = "invalid_input"
                rawMessage = message
            case .networkFailure(let message):
                code = "network_failure"
                rawMessage = message
            case .transportFailure(_, let message):
                code = "transport_failure"
                rawMessage = message
            default:
                code = "unknown_error"
                rawMessage = domain.userFacingMessageKo
            }
        } else {
            code = "unknown_error"
            rawMessage = UserFacingCopy.errorMessageKo(error)
        }

        switch code {
        case "mobile_readonly", "readonly_forbidden", "forbidden":
            return FormattedReviewPolicyError(
                code: code,
                title: "읽기 전용 권한에서는 변경할 수 없습니다",
                detail: rawMessage,
                isConflict: false,
                isKitTooOld: false,
                isReadOnly: true
            )
        case "kit_too_old":
            return FormattedReviewPolicyError(
                code: code,
                title: "구버전 kit에서는 확장 리뷰 정책을 저장할 수 없습니다",
                detail: "프로젝트 kit에 afdesk/9 지원이 필요합니다. (\(rawMessage))",
                isConflict: false,
                isKitTooOld: true,
                isReadOnly: false
            )
        case "review_revision_conflict":
            return FormattedReviewPolicyError(
                code: code,
                title: "다른 기기나 세션에서 리뷰 정책이 먼저 변경되었습니다",
                detail: "입력 중인 초안은 덮어쓰지 않고 유지했습니다. 최신 정책을 다시 불러온 뒤 반영하세요. (\(rawMessage))",
                isConflict: true,
                isKitTooOld: false,
                isReadOnly: false
            )
        case "stack_conflict":
            return FormattedReviewPolicyError(
                code: code,
                title: "스택별 리뷰 정책이 서로 다릅니다",
                detail: "모든 스택이 같은 정책을 가리키도록 최신 정책을 확인한 뒤 전체 정책을 다시 저장하세요. (\(rawMessage))",
                isConflict: true,
                isKitTooOld: false,
                isReadOnly: false
            )
        case "review_policy_required":
            return FormattedReviewPolicyError(
                code: code,
                title: "확장 정책을 지원하는 실행기가 필요합니다",
                detail: rawMessage,
                isConflict: false,
                isKitTooOld: true,
                isReadOnly: false
            )
        case "unauthorized_account":
            return FormattedReviewPolicyError(
                code: code,
                title: "허용되지 않은 계정입니다",
                detail: "소유자에게 허용된 실행기 계정만 선택할 수 있습니다. (\(rawMessage))",
                isConflict: false,
                isKitTooOld: false,
                isReadOnly: false
            )
        case "duplicate_primary_candidate", "duplicate_slot_candidate", "duplicate_slot_id":
            return FormattedReviewPolicyError(
                code: code,
                title: "중복된 슬롯 또는 리뷰어 후보가 있습니다",
                detail: rawMessage,
                isConflict: false,
                isKitTooOld: false,
                isReadOnly: false
            )
        case "unsupported_combination", "invalid_model", "invalid_effort":
            return FormattedReviewPolicyError(
                code: code,
                title: "실행기에서 지원하지 않는 모델 또는 추론 강도 조합입니다",
                detail: rawMessage,
                isConflict: false,
                isKitTooOld: false,
                isReadOnly: false
            )
        default:
            return FormattedReviewPolicyError(
                code: code,
                title: "리뷰 정책을 저장하지 못했습니다",
                detail: rawMessage,
                isConflict: false,
                isKitTooOld: false,
                isReadOnly: false
            )
        }
    }

    public static func canEditPolicy(
        status: ReviewStatus?,
        canEditWorkspace: Bool,
        isSaving: Bool
    ) -> Bool {
        guard let status else { return false }
        return canEditWorkspace && status.supportsPolicyConfig && !isSaving
    }

    public static func canEditFloor(
        status: ReviewStatus?,
        canEditWorkspace: Bool,
        isSaving: Bool
    ) -> Bool {
        guard let status else { return false }
        return canEditWorkspace && status.supportsReviewConfig && !isSaving
    }

    public static func canSaveDraft(
        status: ReviewStatus?,
        draft: ReviewPolicyDraft?,
        baseline: ReviewPolicyDraft?,
        canEditWorkspace: Bool,
        isSaving: Bool,
        isLoadingStatus: Bool = false,
        providers: ProviderDirectory = ProviderDirectory()
    ) -> Bool {
        guard let status, let draft, let baseline else { return false }
        guard canEditWorkspace, status.supportsPolicyConfig, !isSaving, !isLoadingStatus else { return false }
        guard !draft.slots.isEmpty, accountBlockers(draft: draft, status: status, providers: providers).isEmpty else { return false }
        return draft != baseline || status.stackConflict
    }

    private static func classifyWindowLimit(
        provider: String,
        window: ReviewRateLimitWindow
    ) -> ReviewLifecycleBadge? {
        guard window.status.lowercased() != "ok", !window.stale else { return nil }
        let id = window.windowId.lowercased()
        let isFiveHour = id.contains("5h") || id.contains("five") || id.contains("session")
        let isWeekly = id.contains("week") || id.contains("7d")
        guard isFiveHour || isWeekly else { return nil }
        let resetNote = window.resetsAt.flatMap { $0.isEmpty ? nil : "다음 조회 기준 \($0)" } ?? "초기화 시각 미확인"
        let pct = window.usedPercent.map { "사용 \(Int($0.rounded()))%" } ?? "한도 상태 보고됨"
        let limited = window.status.lowercased() == "limited"
        return ReviewLifecycleBadge(
            id: "\(provider)-\(isFiveHour ? "quota_5h" : "quota_weekly")",
            kind: isFiveHour ? .quota5h : .quotaWeekly,
            label: isFiveHour
                ? (limited ? "5시간 한도 소진" : "5시간 한도 임박")
                : (limited ? "주간 한도 소진" : "주간 한도 임박"),
            detail: "\(pct) · \(resetNote)",
            tone: limited ? .failed : .needs
        )
    }

    private static func cleanCandidate(_ candidate: ReviewPolicyCandidate) -> ReviewPolicyCandidate {
        ReviewPolicyCandidate(
            provider: candidate.provider.trimmingCharacters(in: .whitespacesAndNewlines),
            accountId: candidate.accountId.trimmingCharacters(in: .whitespacesAndNewlines),
            model: candidate.model,
            effort: candidate.effort
        )
    }

    private static func defaultProviderForNewSlot(
        status: ReviewStatus,
        existingSlots: [ReviewPolicySlot],
        providers: ProviderDirectory
    ) -> String? {
        let usable = status.units.filter(\.usable)
        let pool = usable.isEmpty ? status.units : usable
        let used = Set(existingSlots.map { providers.key(for: $0.primary.provider) })
        if let unused = pool.first(where: { !used.contains(providers.key(for: $0.provider)) }) {
            return unused.provider
        }
        return pool.first?.provider
    }

    private static func nextSlotId(existingSlots: [ReviewPolicySlot]) -> String {
        let used = Set(existingSlots.map(\.id))
        for index in 1...(existingSlots.count + 32) {
            let candidate = "slot-\(index)"
            if !used.contains(candidate) { return candidate }
        }
        return "slot-\(existingSlots.count + 33)"
    }

    private static func patchCandidate(
        current: ReviewPolicyCandidate,
        provider: String?,
        accountId: String?,
        model: String??,
        effort: String??,
        status: ReviewStatus,
        accounts: [ReviewAccountRecord],
        providers: ProviderDirectory
    ) -> ReviewPolicyCandidate {
        let nextProvider = provider ?? current.provider
        if providers.key(for: nextProvider) != providers.key(for: current.provider) {
            return defaultCandidate(for: nextProvider, status: status, accounts: accounts, providers: providers)
        }
        let resolvedModel: String? = {
            guard let model else { return current.model }
            let trimmed = model?.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed?.isEmpty == false ? trimmed : nil
        }()
        let validEfforts = efforts(for: nextProvider, modelId: resolvedModel, in: status, providers: providers)
        let rawEffort: String? = {
            guard let effort else { return current.effort }
            let trimmed = effort?.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed?.isEmpty == false ? trimmed : nil
        }()
        let resolvedEffort: String? = {
            guard let rawEffort, validEfforts.contains(rawEffort) else { return nil }
            return rawEffort
        }()
        return ReviewPolicyCandidate(
            provider: nextProvider,
            accountId: accountId ?? current.accountId,
            model: resolvedModel,
            effort: resolvedEffort
        )
    }
}
