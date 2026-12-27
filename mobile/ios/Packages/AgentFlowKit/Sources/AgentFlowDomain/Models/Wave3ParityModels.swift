import Foundation

public enum LosslessJSONValue: Codable, Sendable, Equatable, Hashable {
    case null
    case bool(Bool)
    case integer(Int64)
    case number(Double)
    case string(String)
    case array([LosslessJSONValue])
    case object([String: LosslessJSONValue])

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() {
            self = .null
        } else if let value = try? container.decode(Bool.self) {
            self = .bool(value)
        } else if let value = try? container.decode(Int64.self) {
            self = .integer(value)
        } else if let value = try? container.decode(Double.self) {
            self = .number(value)
        } else if let value = try? container.decode(String.self) {
            self = .string(value)
        } else if let value = try? container.decode([LosslessJSONValue].self) {
            self = .array(value)
        } else if let value = try? container.decode([String: LosslessJSONValue].self) {
            self = .object(value)
        } else {
            throw DecodingError.dataCorruptedError(
                in: container,
                debugDescription: "Unsupported JSON value"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .null:
            try container.encodeNil()
        case .bool(let value):
            try container.encode(value)
        case .integer(let value):
            try container.encode(value)
        case .number(let value):
            try container.encode(value)
        case .string(let value):
            try container.encode(value)
        case .array(let value):
            try container.encode(value)
        case .object(let value):
            try container.encode(value)
        }
    }
}

public enum ChannelPairingStatus: String, Sendable, Equatable, Hashable {
    case connected
    case pending
    case expired
    case revoked
    case unknown

    public var localizedLabelKo: String {
        switch self {
        case .connected: return "연결됨"
        case .pending: return "대기 중"
        case .expired: return "만료됨"
        case .revoked: return "철회됨"
        case .unknown: return "상태 확인 필요"
        }
    }
}

public struct PairedChannelSummary: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let provider: String
    public let senderId: String
    public let displayName: String
    public let provenance: String
    public let scopes: [String]
    public let allowedProjects: [String]?
    public let isOwner: Bool
    public let createdAt: String
    public let expiresAt: String
    public let revokedAt: String?

    public init(
        id: String,
        provider: String,
        senderId: String,
        displayName: String,
        provenance: String,
        scopes: [String],
        allowedProjects: [String]?,
        isOwner: Bool,
        createdAt: String,
        expiresAt: String,
        revokedAt: String?
    ) {
        self.id = id
        self.provider = provider
        self.senderId = senderId
        self.displayName = displayName
        self.provenance = provenance
        self.scopes = scopes
        self.allowedProjects = allowedProjects
        self.isOwner = isOwner
        self.createdAt = createdAt
        self.expiresAt = expiresAt
        self.revokedAt = revokedAt
    }

    public func status(at now: Date = Date()) -> ChannelPairingStatus {
        if let revokedAt, !revokedAt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return .revoked
        }
        guard let expiry = Wave3ParityPolicy.parseISO8601(expiresAt) else {
            return .unknown
        }
        return expiry <= now ? .expired : .connected
    }
}

public struct PendingChannelPairingSummary: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let pairingId: String
    public let rawStatus: String
    public let provider: String
    public let senderId: String
    public let displayName: String
    public let requestedScopes: [String]
    public let allowedProjects: [String]?
    public let createdAt: String
    public let expiresAt: String

    public init(
        id: String,
        pairingId: String,
        rawStatus: String,
        provider: String,
        senderId: String,
        displayName: String,
        requestedScopes: [String],
        allowedProjects: [String]?,
        createdAt: String,
        expiresAt: String
    ) {
        self.id = id
        self.pairingId = pairingId
        self.rawStatus = rawStatus
        self.provider = provider
        self.senderId = senderId
        self.displayName = displayName
        self.requestedScopes = requestedScopes
        self.allowedProjects = allowedProjects
        self.createdAt = createdAt
        self.expiresAt = expiresAt
    }

    public func status(at now: Date = Date()) -> ChannelPairingStatus {
        let normalized = rawStatus.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if normalized == "revoked" || normalized == "rejected" || normalized == "cancelled" {
            return .revoked
        }
        if normalized == "expired" {
            return .expired
        }
        if let expiry = Wave3ParityPolicy.parseISO8601(expiresAt), expiry <= now {
            return .expired
        }
        if normalized == "pending" {
            return .pending
        }
        return .unknown
    }
}

public struct ChannelPairingsOverview: Sendable, Equatable {
    public let pairings: [PairedChannelSummary]
    public let pending: [PendingChannelPairingSummary]

    public init(pairings: [PairedChannelSummary], pending: [PendingChannelPairingSummary]) {
        self.pairings = pairings
        self.pending = pending
    }

    public func activePairings(at now: Date = Date()) -> [PairedChannelSummary] {
        pairings.filter { $0.status(at: now) == .connected }
    }

    public func pendingPairings(at now: Date = Date()) -> [PendingChannelPairingSummary] {
        pending.filter { $0.status(at: now) == .pending }
    }

    public func expiredPairings(at now: Date = Date()) -> [PairedChannelSummary] {
        pairings.filter { $0.status(at: now) == .expired }
    }

    public func revokedPairings(at now: Date = Date()) -> [PairedChannelSummary] {
        pairings.filter { $0.status(at: now) == .revoked }
    }

    public func expiredPending(at now: Date = Date()) -> [PendingChannelPairingSummary] {
        pending.filter { $0.status(at: now) == .expired }
    }
}

public struct ChannelActionTicketSummary: Identifiable, Sendable, Equatable, Hashable {
    public let actionId: String
    public let recordId: String
    public let provider: String
    public let channelId: String
    public let project: String
    public let run: String
    public let actionKey: String
    public let op: String
    public let choiceIndex: Int?
    public let choiceKey: String?
    public let createdAt: String
    public let expiresAt: String
    public let consumedAt: String?

    public var id: String { actionId }

    public var isConsumed: Bool {
        consumedAt?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
    }

    public func isExpired(at now: Date = Date()) -> Bool {
        guard !isConsumed, let expiry = Wave3ParityPolicy.parseISO8601(expiresAt) else { return false }
        return expiry <= now
    }

    public func statusLabelKo(at now: Date = Date()) -> String {
        if isConsumed { return "사용됨" }
        if isExpired(at: now) { return "만료됨" }
        return "사용 전"
    }

    public init(
        actionId: String,
        recordId: String,
        provider: String,
        channelId: String,
        project: String,
        run: String,
        actionKey: String,
        op: String,
        choiceIndex: Int? = nil,
        choiceKey: String? = nil,
        createdAt: String,
        expiresAt: String,
        consumedAt: String? = nil
    ) {
        self.actionId = actionId
        self.recordId = recordId
        self.provider = provider
        self.channelId = channelId
        self.project = project
        self.run = run
        self.actionKey = actionKey
        self.op = op
        self.choiceIndex = choiceIndex
        self.choiceKey = choiceKey
        self.createdAt = createdAt
        self.expiresAt = expiresAt
        self.consumedAt = consumedAt
    }
}

public struct ImageEngineSummary: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let label: String
    public let available: Bool
    public let reason: String?
    public let requiresApiKey: Bool
    public let referenceImages: Bool
    public let exactSize: Bool
    public let defaultModel: String

    public init(
        id: String,
        label: String,
        available: Bool,
        reason: String?,
        requiresApiKey: Bool,
        referenceImages: Bool,
        exactSize: Bool,
        defaultModel: String
    ) {
        self.id = id
        self.label = label
        self.available = available
        self.reason = reason
        self.requiresApiKey = requiresApiKey
        self.referenceImages = referenceImages
        self.exactSize = exactSize
        self.defaultModel = defaultModel
    }

    public var isSelectable: Bool {
        available
    }
}

public struct ImageEngineActive: Sendable, Equatable, Hashable {
    public let engine: String?
    public let reason: String?

    public init(engine: String?, reason: String?) {
        self.engine = engine
        self.reason = reason
    }
}

public struct ImageEngineUsage: Sendable, Equatable, Hashable {
    public let date: String
    public let total: UInt64
    public let byProject: [String: UInt64]

    public init(date: String, total: UInt64, byProject: [String: UInt64]) {
        self.date = date
        self.total = total
        self.byProject = byProject
    }
}

public struct ImageEngineOverview: Sendable, Equatable {
    public let engines: [ImageEngineSummary]
    public let active: ImageEngineActive
    public let usage: ImageEngineUsage
    public let dailyCap: UInt64

    public init(
        engines: [ImageEngineSummary],
        active: ImageEngineActive,
        usage: ImageEngineUsage,
        dailyCap: UInt64
    ) {
        self.engines = engines
        self.active = active
        self.usage = usage
        self.dailyCap = dailyCap
    }

    public var selectableEngines: [ImageEngineSummary] {
        engines.filter(\.isSelectable)
    }

    public var hasActiveEngine: Bool {
        guard let engine = active.engine?.trimmingCharacters(in: .whitespacesAndNewlines),
              !engine.isEmpty else {
            return false
        }
        return engines.contains { $0.id == engine && $0.available }
    }
}

public enum UsageBudgetPeriod: String, Sendable, Equatable, Hashable, CaseIterable {
    case daily
    case monthly

    public var localizedLabelKo: String {
        switch self {
        case .daily: return "일간"
        case .monthly: return "월간"
        }
    }
}

public struct UsageBudgetPreference: Identifiable, Sendable, Equatable {
    public let id: String
    public let projectId: String?
    public let period: String
    public let limitUsd: Double
    public let warnAtPercent: Int?
    public let enabled: Bool?
    public let extraFields: [String: LosslessJSONValue]

    public init(
        id: String,
        projectId: String? = nil,
        period: String,
        limitUsd: Double,
        warnAtPercent: Int? = nil,
        enabled: Bool? = nil,
        extraFields: [String: LosslessJSONValue] = [:]
    ) {
        self.id = id
        self.projectId = projectId
        self.period = period
        self.limitUsd = limitUsd
        self.warnAtPercent = warnAtPercent
        self.enabled = enabled
        self.extraFields = extraFields
    }
}

public struct UsagePricePreference: Sendable, Equatable {
    public let provider: String
    public let model: String
    public let inputPerMTok: Double?
    public let outputPerMTok: Double?
    public let cacheReadPerMTok: Double?
    public let cacheWritePerMTok: Double?
    public let extraFields: [String: LosslessJSONValue]

    public init(
        provider: String,
        model: String,
        inputPerMTok: Double? = nil,
        outputPerMTok: Double? = nil,
        cacheReadPerMTok: Double? = nil,
        cacheWritePerMTok: Double? = nil,
        extraFields: [String: LosslessJSONValue] = [:]
    ) {
        self.provider = provider
        self.model = model
        self.inputPerMTok = inputPerMTok
        self.outputPerMTok = outputPerMTok
        self.cacheReadPerMTok = cacheReadPerMTok
        self.cacheWritePerMTok = cacheWritePerMTok
        self.extraFields = extraFields
    }
}

public struct UsagePreferencesPayload: Sendable, Equatable {
    public let timezone: String?
    public let rateLimitWarnPercent: Int?
    public let budgets: [UsageBudgetPreference]?
    public let prices: [UsagePricePreference]?
    public let extraFields: [String: LosslessJSONValue]

    public init(
        timezone: String? = nil,
        rateLimitWarnPercent: Int? = nil,
        budgets: [UsageBudgetPreference]? = nil,
        prices: [UsagePricePreference]? = nil,
        extraFields: [String: LosslessJSONValue] = [:]
    ) {
        self.timezone = timezone
        self.rateLimitWarnPercent = rateLimitWarnPercent
        self.budgets = budgets
        self.prices = prices
        self.extraFields = extraFields
    }
}

public struct UsagePreferences: Sendable, Equatable {
    public let settings: UsagePreferencesPayload
    public let bundledPrices: [UsagePricePreference]

    public init(settings: UsagePreferencesPayload, bundledPrices: [UsagePricePreference]) {
        self.settings = settings
        self.bundledPrices = bundledPrices
    }
}

public enum UsageSettingsMerger {
    public static func mergeEditedHeaderFields(
        latest: UsagePreferencesPayload,
        baseline: UsagePreferencesPayload,
        editedTimezone: String?,
        editedRateLimitWarnPercent: Int?
    ) -> (payload: UsagePreferencesPayload, preservedConcurrentChanges: Bool) {
        let resolvedTimezone = editedTimezone != baseline.timezone ? editedTimezone : latest.timezone
        let resolvedPercent = editedRateLimitWarnPercent != baseline.rateLimitWarnPercent
            ? editedRateLimitWarnPercent
            : latest.rateLimitWarnPercent
        let concurrentChanged = latest.budgets != baseline.budgets
            || latest.prices != baseline.prices
            || latest.extraFields != baseline.extraFields
        let merged = UsagePreferencesPayload(
            timezone: resolvedTimezone,
            rateLimitWarnPercent: resolvedPercent,
            budgets: latest.budgets,
            prices: latest.prices,
            extraFields: latest.extraFields
        )
        return (merged, concurrentChanged)
    }
}

public enum UsageSettingsValidator {
    public static func validate(_ payload: UsagePreferencesPayload) throws {
        if let timezone = payload.timezone {
            if timezone.trimmingCharacters(in: .whitespacesAndNewlines).count > 128 {
                throw DomainError.invalidInput("시간대 값은 128자 이내여야 합니다.")
            }
        }
        if let rateLimitWarnPercent = payload.rateLimitWarnPercent {
            try validatePercent(rateLimitWarnPercent, label: "한도 경고 비율")
        }
        if let budgets = payload.budgets {
            var seenIds = Set<String>()
            for budget in budgets {
                let cleanId = budget.id.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !cleanId.isEmpty else {
                    throw DomainError.invalidInput("예산 ID가 비어 있습니다.")
                }
                guard seenIds.insert(cleanId).inserted else {
                    throw DomainError.invalidInput("중복된 예산 ID가 있습니다: \(cleanId)")
                }
                if let projectId = budget.projectId,
                   projectId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    throw DomainError.invalidInput("예산의 프로젝트 ID가 비어 있습니다.")
                }
                guard UsageBudgetPeriod(rawValue: budget.period) != nil else {
                    throw DomainError.invalidInput("예산 기간은 daily 또는 monthly만 허용됩니다.")
                }
                guard budget.limitUsd.isFinite && budget.limitUsd > 0 else {
                    throw DomainError.invalidInput("예산 한도는 0보다 커야 합니다.")
                }
                if let warn = budget.warnAtPercent {
                    try validatePercent(warn, label: "예산 경고 비율")
                }
            }
        }
        if let prices = payload.prices {
            for price in prices {
                guard !price.provider.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                    throw DomainError.invalidInput("가격표의 제공자 이름이 비어 있습니다.")
                }
                guard !price.model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                    throw DomainError.invalidInput("가격표의 모델 이름이 비어 있습니다.")
                }
                for value in [price.inputPerMTok, price.outputPerMTok, price.cacheReadPerMTok, price.cacheWritePerMTok] {
                    if let rate = value, !(rate.isFinite && rate >= 0) {
                        throw DomainError.invalidInput("가격 단가는 0 이상이어야 합니다.")
                    }
                }
            }
        }
    }

    private static func validatePercent(_ value: Int, label: String) throws {
        guard (1...100).contains(value) else {
            throw DomainError.invalidInput("\(label)은 1~100 사이 정수여야 합니다.")
        }
    }
}

public struct HostSetupFix: Sendable, Equatable, Hashable {
    public let kind: String
    public let command: String
    public let url: String?

    public init(kind: String, command: String, url: String?) {
        self.kind = kind
        self.command = command
        self.url = url
    }
}

public struct HostSetupBrokenExecutable: Sendable, Equatable, Hashable {
    public let path: String
    public let code: String
    public let reason: String
    public let target: String?

    public init(path: String, code: String, reason: String, target: String?) {
        self.path = path
        self.code = code
        self.reason = reason
        self.target = target
    }
}

public struct HostSetupCheck: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let label: String
    public let state: String
    public let installed: Bool
    public let version: String?
    public let executablePath: String?
    public let loggedIn: Bool?
    public let authMethod: String?
    public let account: String?
    public let loginExpiresAt: String?
    public let loginDeferredToSession: Bool
    public let message: String
    public let detail: String?
    public let fix: HostSetupFix?
    public let durationMs: UInt64
    public let broken: [HostSetupBrokenExecutable]

    public init(
        id: String,
        label: String,
        state: String,
        installed: Bool,
        version: String?,
        executablePath: String?,
        loggedIn: Bool?,
        authMethod: String?,
        account: String?,
        loginExpiresAt: String?,
        loginDeferredToSession: Bool,
        message: String,
        detail: String?,
        fix: HostSetupFix?,
        durationMs: UInt64,
        broken: [HostSetupBrokenExecutable]
    ) {
        self.id = id
        self.label = label
        self.state = state
        self.installed = installed
        self.version = version
        self.executablePath = executablePath
        self.loggedIn = loggedIn
        self.authMethod = authMethod
        self.account = account
        self.loginExpiresAt = loginExpiresAt
        self.loginDeferredToSession = loginDeferredToSession
        self.message = message
        self.detail = detail
        self.fix = fix
        self.durationMs = durationMs
        self.broken = broken
    }

    public var isEffectivelyReady: Bool {
        installed && state.lowercased() == "ready" && loggedIn != false
    }

    public var loginStatusLabelKo: String {
        guard installed else { return "미설치" }
        switch loggedIn {
        case true?: return "로그인됨"
        case false?: return "로그인 필요"
        case nil: return "미확인"
        }
    }
}

public struct HostSetupWarning: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let message: String

    public init(id: String, message: String) {
        self.id = id
        self.message = message
    }
}

public struct HostSetupStatus: Sendable, Equatable {
    public let checkedAt: String
    public let setupCompleted: Bool
    public let ready: Bool
    public let checks: [HostSetupCheck]
    public let warnings: [HostSetupWarning]

    public init(
        checkedAt: String,
        setupCompleted: Bool,
        ready: Bool,
        checks: [HostSetupCheck],
        warnings: [HostSetupWarning]
    ) {
        self.checkedAt = checkedAt
        self.setupCompleted = setupCompleted
        self.ready = ready
        self.checks = checks
        self.warnings = warnings
    }

    public var hasUninstalledCheck: Bool {
        checks.contains { !$0.installed }
    }

    public var isVerifiedReady: Bool {
        ready && setupCompleted && !hasUninstalledCheck
    }
}

public struct SignOutOutcome: Sendable, Equatable {
    public let ok: Bool
    public let hostId: String

    public init(ok: Bool, hostId: String) {
        self.ok = ok
        self.hostId = hostId
    }
}

public enum SessionWorktreeStatus: String, Sendable, Equatable, Hashable {
    case none
    case removed
    case keptChanges = "kept_changes"
    case skippedExternal = "skipped_external"
    case failed
    case unknown

    public init(wire: String) {
        self = Self(rawValue: wire) ?? .unknown
    }

    public var isPreserved: Bool {
        self == .keptChanges || self == .skippedExternal || self == .failed
    }

    public var requiresNotice: Bool {
        isPreserved || self == .unknown
    }

    public var localizedLabelKo: String {
        switch self {
        case .none: return "전용 작업 폴더 없음"
        case .removed: return "작업 폴더 정리됨"
        case .keptChanges: return "변경된 작업 폴더 보존됨"
        case .skippedExternal: return "외부 작업 폴더 보존됨"
        case .failed: return "작업 폴더 정리 실패"
        case .unknown: return "작업 폴더 상태 확인 필요"
        }
    }
}

public struct SessionWorktreeOutcome: Sendable, Equatable {
    public let status: SessionWorktreeStatus
    public let rawStatus: String
    public let reason: String?
    public let message: String?

    public init(
        status: SessionWorktreeStatus,
        rawStatus: String,
        reason: String? = nil,
        message: String?
    ) {
        self.status = status
        self.rawStatus = rawStatus
        self.reason = reason
        self.message = message
    }

    public var isFailure: Bool {
        status == .failed
    }

    public var noticeKo: String? {
        guard status.requiresNotice else { return nil }
        let cleanReason = reason?.trimmingCharacters(in: .whitespacesAndNewlines)
        let nonEmptyReason = (cleanReason?.isEmpty == false) ? cleanReason : nil
        let cleanMessage = message?.trimmingCharacters(in: .whitespacesAndNewlines)
        let nonEmptyMessage = (cleanMessage?.isEmpty == false) ? cleanMessage : nil
        let explainedByMessage: Set<String> = ["unsafe_worktree", "inspection_failed", "open_handles", "cleanup_busy"]
        let known = nonEmptyReason.flatMap(Self.reasonKo)
        let detail: String?
        if let known {
            if let nonEmptyReason, explainedByMessage.contains(nonEmptyReason), let nonEmptyMessage {
                detail = "\(known)\n\(nonEmptyMessage)"
            } else {
                detail = known
            }
        } else if let nonEmptyMessage {
            detail = nonEmptyMessage
        } else if let nonEmptyReason {
            detail = "까닭 코드: \(nonEmptyReason)"
        } else {
            switch status {
            case .keptChanges: detail = Self.reasonKo("dirty_files")
            case .skippedExternal: detail = Self.reasonKo("external_origin")
            default: detail = nil
            }
        }
        return [status.localizedLabelKo, detail].compactMap { $0 }.joined(separator: "\n")
    }

    private static func reasonKo(_ reason: String) -> String? {
        switch reason {
        case "external_origin": return "외부에서 등록한 폴더를 보존했습니다."
        case "unknown_origin": return "생성 출처를 확인할 수 없어 폴더를 보존했습니다."
        case "unapproved_repository", "unsafe_worktree": return "안전상 워크트리 폴더를 보존했습니다."
        case "identity_unavailable": return "등록 지문을 확인할 수 없어 폴더를 보존했습니다."
        case "identity_mismatch", "path_changed": return "경로나 워크트리가 바뀌어 폴더를 보존했습니다."
        case "active_session": return "이 경로를 사용하는 실행 중인 세션이나 턴이 있어 폴더를 보존했습니다."
        case "open_terminal": return "터미널이 열려 있어 폴더를 보존했습니다."
        case "dirty_files": return "커밋되지 않은 변경이나 추적되지 않은 파일이 있어 폴더를 보존했습니다."
        case "ignored_files": return "Git이 무시하는 파일이 있어 폴더를 보존했습니다."
        case "git_locked", "cleanup_busy": return "Git 잠금 또는 다른 정리 작업이 진행 중이어서 폴더를 보존했습니다."
        case "open_handles": return "폴더를 사용 중인 프로그램이 있어 폴더를 보존했습니다."
        case "missing": return "등록된 워크트리 폴더를 찾을 수 없습니다."
        case "inspection_failed": return "워크트리 안전 검사를 완료할 수 없어 폴더를 보존했습니다."
        case "session_unarchived": return "보관이 해제되어 폴더를 보존했습니다."
        case "already_removed": return "이미 삭제가 완료된 워크트리입니다."
        default: return nil
        }
    }
}

public struct SessionArchiveOutcome: Sendable, Equatable {
    public let session: ProjectSessionSummary
    public let worktree: SessionWorktreeOutcome
    public let seq: Int64

    public init(session: ProjectSessionSummary, worktree: SessionWorktreeOutcome, seq: Int64) {
        self.session = session
        self.worktree = worktree
        self.seq = seq
    }
}

public enum HarnessRunSource: String, Sendable, Equatable, Hashable {
    case projection
    case session
    case bot
    case unknown

    public var localizedLabelKo: String {
        switch self {
        case .projection: return "원장 실행"
        case .session: return "세션 실행"
        case .bot: return "봇 실행"
        case .unknown: return "기타 실행"
        }
    }
}

public struct HarnessRunSummary: Identifiable, Sendable, Equatable {
    public let schema: Int
    public let runId: String
    public let projectId: String
    public let provider: String
    public let state: String
    public let connected: Bool
    public let readOnly: Bool
    public let lastObservedAt: Date?
    public let sessionId: String?
    public let botId: String?
    public let domain: String?
    public let model: String?
    public let cardKey: String?
    public let origin: String?
    public let desired: String?

    public var id: String { runId }

    public var source: HarnessRunSource {
        if cardKey != nil || origin != nil || desired != nil {
            return .projection
        }
        if botId != nil {
            return .bot
        }
        if sessionId != nil {
            return .session
        }
        return .unknown
    }

    public init(
        schema: Int,
        runId: String,
        projectId: String,
        provider: String,
        state: String,
        connected: Bool,
        readOnly: Bool,
        lastObservedAt: Date?,
        sessionId: String?,
        botId: String?,
        domain: String?,
        model: String?,
        cardKey: String?,
        origin: String?,
        desired: String?
    ) {
        self.schema = schema
        self.runId = runId
        self.projectId = projectId
        self.provider = provider
        self.state = state
        self.connected = connected
        self.readOnly = readOnly
        self.lastObservedAt = lastObservedAt
        self.sessionId = sessionId
        self.botId = botId
        self.domain = domain
        self.model = model
        self.cardKey = cardKey
        self.origin = origin
        self.desired = desired
    }
}

public struct HarnessProgressOverview: Sendable, Equatable {
    public let schema: Int
    public let generatedAt: String
    public let runs: [HarnessRunSummary]
    public let managedRunCount: Int
    public let ok: Bool

    public init(
        schema: Int,
        generatedAt: String,
        runs: [HarnessRunSummary],
        managedRunCount: Int,
        ok: Bool
    ) {
        self.schema = schema
        self.generatedAt = generatedAt
        self.runs = runs
        self.managedRunCount = managedRunCount
        self.ok = ok
    }
}

public enum Wave3ParityPolicy {
    public static func canSaveUsageSettings(scope: MobileScope?) -> Bool {
        scope == .standard
    }

    public static func canArchiveSession(scope: MobileScope?) -> Bool {
        scope == .standard
    }

    public static func canSignOut(hasActiveProfile: Bool) -> Bool {
        hasActiveProfile
    }

    public static func canExecutePersonalAction(
        scope: MobileScope?,
        capabilities: PersonalCapabilitiesSnapshot,
        action: PersonalActionRecord,
        estopActive: Bool = false,
        now: Date = Date()
    ) -> Bool {
        guard !estopActive,
              scope == .standard,
              capabilities.schemaVerified,
              capabilities.assistAction == .available else {
            return false
        }
        return action.canExecute(at: now)
    }

    public static func canReconcilePersonalAction(
        scope: MobileScope?,
        capabilities: PersonalCapabilitiesSnapshot,
        action: PersonalActionRecord,
        estopActive: Bool = false
    ) -> Bool {
        guard !estopActive,
              scope == .standard,
              capabilities.schemaVerified,
              capabilities.assistAction == .available else {
            return false
        }
        return action.needsReconcile
    }

    public static func isValidActionId(_ raw: String) -> Bool {
        guard !raw.isEmpty, raw.utf8.count <= 96 else { return false }
        return raw.utf8.allSatisfy { byte in
            (byte >= 48 && byte <= 57)
                || (byte >= 65 && byte <= 90)
                || (byte >= 97 && byte <= 122)
                || byte == 95
                || byte == 45
        }
    }

    public static func isValidProviderResultId(_ raw: String) -> Bool {
        guard !raw.isEmpty, raw.utf8.count <= 128 else { return false }
        return raw.utf8.allSatisfy { byte in
            (byte >= 48 && byte <= 57)
                || (byte >= 65 && byte <= 90)
                || (byte >= 97 && byte <= 122)
                || byte == 95
                || byte == 45
                || byte == 46
                || byte == 58
        }
    }

    public static func parseISO8601(_ raw: String) -> Date? {
        let fractional = ISO8601DateFormatter()
        fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let parsed = fractional.date(from: raw) {
            return parsed
        }
        let standard = ISO8601DateFormatter()
        standard.formatOptions = [.withInternetDateTime]
        return standard.date(from: raw)
    }
}
