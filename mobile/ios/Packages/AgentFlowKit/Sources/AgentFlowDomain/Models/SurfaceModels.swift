import Foundation

// MARK: - Relative time

public enum RelativeAge {
    /// "방금", "11분 전", "3시간 전", "2일 전".
    public static func label(from date: Date, now: Date) -> String {
        let seconds = max(0, Int(now.timeIntervalSince(date)))
        if seconds < 60 { return "방금" }
        if seconds < 3600 { return "\(seconds / 60)분 전" }
        if seconds < 86_400 { return "\(seconds / 3600)시간 전" }
        return "\(seconds / 86_400)일 전"
    }
}

// MARK: - Notifications (알림함)

public enum NotificationKind: String, Sendable, Equatable, Hashable {
    case needsYou
    case ready
    case blocked
    case backoff
    case cleanup
    case info

    public var cardState: CardState {
        switch self {
        case .needsYou: return .needsYou
        case .ready: return .readyToMerge
        case .blocked: return .blocked
        case .backoff: return .working
        case .cleanup: return .aborting
        case .info: return .idle
        }
    }
}

public struct NotificationItem: Identifiable, Sendable, Equatable, Hashable {
    public static let protectedKinds: Set<String> = [
        "approval",
        "question",
        "triage",
        "setup_change",
        "conflict",
        "handover",
        "escalated",
        "spec_approval",
        "attach_stalled"
    ]

    public let id: String
    public let title: String
    public let kind: NotificationKind
    public let isError: Bool
    /// Nil when the server sent no time; the UI then omits the age instead of inventing one.
    public let createdAt: Date?
    /// The server's own `kind` when this app does not know it; shown instead of being hidden.
    public let rawKind: String?
    public let isApproval: Bool
    public let sessionId: String?
    public let projectId: String?
    public let requestId: String?
    public let status: String?
    public let isOpen: Bool

    public var isProtectedForSift: Bool {
        if isApproval || kind == .needsYou { return true }
        if id.hasPrefix("af:") || id.hasPrefix("wreq-") { return true }
        guard let raw = rawKind?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !raw.isEmpty else {
            return false
        }
        return Self.protectedKinds.contains(raw)
    }

    public init(
        id: String,
        title: String,
        kind: NotificationKind,
        isError: Bool,
        createdAt: Date?,
        rawKind: String? = nil,
        isApproval: Bool = false,
        sessionId: String? = nil,
        projectId: String? = nil,
        requestId: String? = nil,
        status: String? = nil,
        isOpen: Bool = true
    ) {
        self.isApproval = isApproval
        self.sessionId = sessionId
        self.projectId = projectId
        self.requestId = requestId
        self.status = status
        self.isOpen = isOpen
        self.rawKind = rawKind
        self.id = id
        self.title = title
        self.kind = kind
        self.isError = isError
        self.createdAt = createdAt
    }
}

public enum NotificationFilter: Sendable, Equatable, Hashable {
    case all
    case unread
    case error

    public var label: String {
        switch self {
        case .all: return "전체"
        case .unread: return "안 읽음"
        case .error: return "오류"
        }
    }
}

public struct InboxDismissResult: Sendable, Equatable {
    public let updated: Int
    public let skippedAfIds: [String]

    public init(updated: Int, skippedAfIds: [String] = []) {
        self.updated = updated
        self.skippedAfIds = skippedAfIds
    }
}

public struct NotificationsState: Sendable, Equatable {
    public var items: [NotificationItem]
    public var readIds: Set<String>
    public var lastReadAt: Date?
    public var filter: NotificationFilter
    public var isLoading: Bool
    public var errorMessage: String?
    public var mutatingIds: Set<String>
    public var actionError: String?
    public var dismissingIds: Set<String> = []
    public var dismissNotice: String?
    public fileprivate(set) var snapshotRevision: Int = 0
    public fileprivate(set) var loadGeneration = 0

    public init(
        items: [NotificationItem] = [],
        readIds: Set<String> = [],
        lastReadAt: Date? = nil,
        filter: NotificationFilter = .all,
        isLoading: Bool = false,
        errorMessage: String? = nil,
        mutatingIds: Set<String> = [],
        actionError: String? = nil
    ) {
        self.items = items
        self.readIds = readIds
        self.lastReadAt = lastReadAt
        self.filter = filter
        self.isLoading = isLoading
        self.errorMessage = errorMessage
        self.mutatingIds = mutatingIds
        self.actionError = actionError
    }

    public var unreadCount: Int {
        items.filter { !readIds.contains($0.id) }.count
    }
    public var errorCount: Int { items.filter(\.isError).count }

    public func count(for filter: NotificationFilter) -> Int {
        switch filter {
        case .all: return items.count
        case .unread: return unreadCount
        case .error: return errorCount
        }
    }

    /// 안 읽음 and 오류 disappear when they would be empty.
    public var visibleFilters: [NotificationFilter] {
        [.all] + [NotificationFilter.unread, .error].filter { count(for: $0) > 0 }
    }

    public var visibleItems: [NotificationItem] {
        switch filter {
        case .all: return items
        case .unread: return items.filter { !readIds.contains($0.id) }
        case .error: return items.filter(\.isError)
        }
    }
}

public enum NotificationsIntent: Sendable, Equatable {
    case load
    case readIdsRestored(Set<String>)
    case lastReadRestored(Date?)
    case loaded([NotificationItem])
    case loadFailed(String)
    case loadDiscarded(generation: Int)
    case resetForConnectionChange
    case select(NotificationFilter)
    case markRead(String)
    case markAllRead
    case dismiss(String)
    case resolve(String)
    case retry(String)
    case actionSucceeded(id: String)
    case actionFailed(id: String, message: String)
    case clearActionError
    case dismissed(id: String, result: InboxDismissResult)
    case dismissFailed(id: String, message: String)
    case clearDismissNotice
}

public enum NotificationsEffect: Sendable, Equatable {
    case restoreReadIds
    case fetchNotifications(generation: Int)
    case persistReadIds(Set<String>)
    case persistLastRead(Date?)
    case dismissNotification(id: String)
    case resolveNotification(id: String)
    case retryNotification(id: String)
}

public struct NotificationsReducer: MviReducer {
    public init() {}

    public func reduce(
        state: NotificationsState,
        intent: NotificationsIntent
    ) -> ReduceResult<NotificationsState, NotificationsEffect> {
        var next = state
        switch intent {
        case .load:
            next.isLoading = true
            next.errorMessage = nil
            next.loadGeneration += 1
            return ReduceResult(state: next, effects: [.restoreReadIds, .fetchNotifications(generation: next.loadGeneration)])
        case .readIdsRestored(let ids):
            next.readIds = ids
            return ReduceResult(state: next)
        case .lastReadRestored(let date):
            next.lastReadAt = date
            return ReduceResult(state: next)
        case .loaded(let items):
            next.isLoading = false
            next.items = items.sorted {
                switch ($0.createdAt, $1.createdAt) {
                case let (lhs?, rhs?): return lhs > rhs
                case (.some, .none): return true
                case (.none, .some): return false
                case (.none, .none): return $0.id < $1.id
                }
            }
            let loadedIds = Set(items.map(\.id))
            next.readIds = next.readIds.intersection(loadedIds)
            next.dismissingIds = next.dismissingIds.intersection(loadedIds)
            next.mutatingIds = next.mutatingIds.intersection(loadedIds)
            next.snapshotRevision += 1
            if !next.visibleFilters.contains(next.filter) { next.filter = .all }
            return ReduceResult(state: next, effects: [.persistReadIds(next.readIds)])
        case .loadFailed(let message):
            next.isLoading = false
            next.errorMessage = message
            return ReduceResult(state: next)
        case .loadDiscarded(let generation):
            guard generation == next.loadGeneration else { return ReduceResult(state: next) }
            next.isLoading = false
            return ReduceResult(state: next)
        case .resetForConnectionChange:
            next = NotificationsState()
            next.loadGeneration = state.loadGeneration + 1
            return ReduceResult(state: next)
        case .select(let filter):
            next.filter = filter
            return ReduceResult(state: next)
        case .markRead(let id):
            guard next.items.contains(where: { $0.id == id }), !next.readIds.contains(id) else {
                return ReduceResult(state: next)
            }
            next.readIds.insert(id)
            if !next.visibleFilters.contains(next.filter) { next.filter = .all }
            return ReduceResult(state: next, effects: [.persistReadIds(next.readIds)])
        case .markAllRead:
            next.readIds = Set(next.items.map(\.id))
            let newestItemDate = next.items.compactMap(\.createdAt).max()
            let candidate = newestItemDate ?? Date()
            if let existing = next.lastReadAt {
                next.lastReadAt = max(existing, candidate)
            } else {
                next.lastReadAt = candidate
            }
            if !next.visibleFilters.contains(next.filter) { next.filter = .all }
            return ReduceResult(state: next, effects: [.persistReadIds(next.readIds), .persistLastRead(next.lastReadAt)])
        case .dismiss(let id):
            guard next.items.contains(where: { $0.id == id }),
                  !next.dismissingIds.contains(id),
                  !next.mutatingIds.contains(id) else {
                return ReduceResult(state: next)
            }
            next.dismissingIds.insert(id)
            next.dismissNotice = nil
            return ReduceResult(state: next, effects: [.dismissNotification(id: id)])
        case .resolve(let id):
            guard next.items.contains(where: { $0.id == id }),
                  !next.mutatingIds.contains(id),
                  !next.dismissingIds.contains(id) else {
                return ReduceResult(state: next)
            }
            next.mutatingIds.insert(id)
            next.actionError = nil
            return ReduceResult(state: next, effects: [.resolveNotification(id: id)])
        case .retry(let id):
            guard next.items.contains(where: { $0.id == id }),
                  !next.mutatingIds.contains(id),
                  !next.dismissingIds.contains(id) else {
                return ReduceResult(state: next)
            }
            next.mutatingIds.insert(id)
            next.actionError = nil
            return ReduceResult(state: next, effects: [.retryNotification(id: id)])
        case .actionSucceeded(let id):
            next.mutatingIds.remove(id)
            next.actionError = nil
            next.isLoading = true
            next.loadGeneration += 1
            return ReduceResult(state: next, effects: [.fetchNotifications(generation: next.loadGeneration)])
        case .actionFailed(let id, let message):
            next.mutatingIds.remove(id)
            next.actionError = message
            return ReduceResult(state: next)
        case .clearActionError:
            next.actionError = nil
            return ReduceResult(state: next)
        case .dismissed(let id, let result):
            next.dismissingIds.remove(id)
            if result.skippedAfIds.contains(id) {
                next.dismissNotice = "치울 수 없는 항목이에요."
                return ReduceResult(state: next)
            }
            guard result.updated > 0 else {
                next.dismissNotice = "이미 처리됐거나 치울 수 없는 항목이에요."
                return ReduceResult(state: next)
            }
            next.items.removeAll { $0.id == id }
            next.readIds.remove(id)
            next.dismissNotice = nil
            if !next.visibleFilters.contains(next.filter) { next.filter = .all }
            return ReduceResult(state: next, effects: [.persistReadIds(next.readIds)])
        case .dismissFailed(let id, let message):
            next.dismissingIds.remove(id)
            next.dismissNotice = message
            return ReduceResult(state: next)
        case .clearDismissNotice:
            next.dismissNotice = nil
            return ReduceResult(state: next)
        }
    }
}

// MARK: - Usage (사용량, read-only)

public struct UsageLimitWindow: Identifiable, Sendable, Equatable, Hashable {
    public enum Status: String, Sendable, Equatable, Hashable {
        case ok
        case warning
        case limited
    }

    public let id: String
    public let label: String
    public let status: Status
    public let usedPercent: Int?
    public let resetsAt: Date?
    public let measuredAt: Date?
    public let windowMinutes: Int?
    public let provider: String?
    public let providerDisplayName: String?
    public let accountId: String?
    public let accountLabel: String?
    public let rawLabel: String?
    public let stale: Bool
    public let billingInactive: Bool

    public var remainingPercent: Int? {
        usedPercent.map { min(100, max(0, 100 - $0)) }
    }

    public init(
        id: String,
        label: String,
        status: Status,
        usedPercent: Int?,
        resetsAt: Date?,
        measuredAt: Date? = nil,
        windowMinutes: Int? = nil,
        provider: String? = nil,
        providerDisplayName: String? = nil,
        accountId: String? = nil,
        accountLabel: String? = nil,
        rawLabel: String? = nil,
        stale: Bool = false,
        billingInactive: Bool = false
    ) {
        self.id = id
        self.label = label
        self.status = status
        self.usedPercent = usedPercent
        self.resetsAt = resetsAt
        self.measuredAt = measuredAt
        self.windowMinutes = windowMinutes
        self.provider = provider
        self.providerDisplayName = providerDisplayName
        self.accountId = accountId
        self.accountLabel = accountLabel
        self.rawLabel = rawLabel
        self.stale = stale
        self.billingInactive = billingInactive
    }
}

public struct UsageSeriesBreakdown: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let key: String
    public let label: String
    public let provider: String?
    public let costUsd: Double
    public let resolvedCostUsd: Double?
    public let costStatus: String?
    public let unpricedTurns: Int
    public let tokens: Int
    public let dailyCostUsd: [Double]
    public let dailyResolvedCostUsd: [Double?]
    public let dailyTokens: [Int]

    public init(
        id: String,
        key: String,
        label: String,
        provider: String? = nil,
        costUsd: Double,
        resolvedCostUsd: Double? = nil,
        costStatus: String? = nil,
        unpricedTurns: Int = 0,
        tokens: Int,
        dailyCostUsd: [Double],
        dailyResolvedCostUsd: [Double?] = [],
        dailyTokens: [Int]
    ) {
        self.id = id
        self.key = key
        self.label = label
        self.provider = provider
        self.costUsd = costUsd
        self.resolvedCostUsd = resolvedCostUsd
        self.costStatus = costStatus
        self.unpricedTurns = unpricedTurns
        self.tokens = tokens
        self.dailyCostUsd = dailyCostUsd
        self.dailyResolvedCostUsd = dailyResolvedCostUsd
        self.dailyTokens = dailyTokens
    }
}

public struct UsageProviderAccountSummary: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let provider: String
    public let accountId: String
    public let displayName: String
    public let accountLabel: String?
    public let state: String
    public let validity: String
    public let unavailableReason: String?
    public let nextFetchAllowedAt: Date?
    public let manualRefreshAllowed: Bool
    public let minIntervalSeconds: Int

    public init(
        id: String,
        provider: String,
        accountId: String,
        displayName: String,
        accountLabel: String? = nil,
        state: String = "unknown",
        validity: String = "unavailable",
        unavailableReason: String? = nil,
        nextFetchAllowedAt: Date? = nil,
        manualRefreshAllowed: Bool = false,
        minIntervalSeconds: Int = 60
    ) {
        self.id = id
        self.provider = provider
        self.accountId = accountId
        self.displayName = displayName
        self.accountLabel = accountLabel
        self.state = state
        self.validity = validity
        self.unavailableReason = unavailableReason
        self.nextFetchAllowedAt = nextFetchAllowedAt
        self.manualRefreshAllowed = manualRefreshAllowed
        self.minIntervalSeconds = minIntervalSeconds
    }
}

public struct UsageBudgetRow: Identifiable, Sendable, Equatable, Hashable {
    public enum State: String, Sendable, Equatable, Hashable {
        case ok
        case warning
        case exceeded

        public var labelKo: String {
            switch self {
            case .ok: return "정상"
            case .warning: return "한도 근접"
            case .exceeded: return "한도 초과"
            }
        }
    }

    public let id: String
    public let scopeName: String
    public let isDaily: Bool
    public let warnAtPercent: Int
    public let state: State
    public let spentUsd: Double
    public let limitUsd: Double

    public init(
        id: String,
        scopeName: String,
        isDaily: Bool,
        warnAtPercent: Int,
        state: State,
        spentUsd: Double,
        limitUsd: Double
    ) {
        self.id = id
        self.scopeName = scopeName
        self.isDaily = isDaily
        self.warnAtPercent = warnAtPercent
        self.state = state
        self.spentUsd = spentUsd
        self.limitUsd = limitUsd
    }

    public var periodLabelKo: String {
        "\(isDaily ? "하루" : "달") · \(warnAtPercent)%에서 알림"
    }

    public var fraction: Double {
        limitUsd > 0 ? min(1, spentUsd / limitUsd) : 0
    }
}

public struct UsageTokenTotalsSummary: Sendable, Equatable, Hashable {
    public let inputTokens: Int
    public let outputTokens: Int
    public let cacheReadTokens: Int
    public let cacheWriteTokens: Int
    public let reasoningTokens: Int
    public let totalTokens: Int
    public let costUsd: Double?
    public let resolvedCostUsd: Double?
    public let costStatus: String
    public let unpricedTurns: Int
    public let turns: Int

    public init(
        inputTokens: Int = 0,
        outputTokens: Int = 0,
        cacheReadTokens: Int = 0,
        cacheWriteTokens: Int = 0,
        reasoningTokens: Int = 0,
        totalTokens: Int = 0,
        costUsd: Double? = nil,
        resolvedCostUsd: Double? = nil,
        costStatus: String = "",
        unpricedTurns: Int = 0,
        turns: Int = 0
    ) {
        self.inputTokens = inputTokens
        self.outputTokens = outputTokens
        self.cacheReadTokens = cacheReadTokens
        self.cacheWriteTokens = cacheWriteTokens
        self.reasoningTokens = reasoningTokens
        self.totalTokens = totalTokens
        self.costUsd = costUsd
        self.resolvedCostUsd = resolvedCostUsd
        self.costStatus = costStatus
        self.unpricedTurns = unpricedTurns
        self.turns = turns
    }
}

public struct UsageAccountBucket: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let key: String
    public let hostId: String?
    public let provider: String
    public let accountId: String
    public let label: String
    public let accountSource: String?
    public let totals: UsageTokenTotalsSummary

    public init(
        key: String,
        hostId: String? = nil,
        provider: String,
        accountId: String,
        label: String,
        accountSource: String? = nil,
        totals: UsageTokenTotalsSummary
    ) {
        self.id = key.isEmpty ? "\(provider):\(accountId)" : key
        self.key = key
        self.hostId = hostId
        self.provider = provider
        self.accountId = accountId
        self.label = label
        self.accountSource = accountSource
        self.totals = totals
    }
}

public struct UsageDailyAccountRow: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let date: String
    public let hostId: String?
    public let provider: String
    public let accountId: String
    public let label: String
    public let accountSource: String?
    public let totals: UsageTokenTotalsSummary

    public init(
        date: String,
        hostId: String? = nil,
        provider: String,
        accountId: String,
        label: String,
        accountSource: String? = nil,
        totals: UsageTokenTotalsSummary
    ) {
        self.id = "\(date):\(provider):\(accountId)"
        self.date = date
        self.hostId = hostId
        self.provider = provider
        self.accountId = accountId
        self.label = label
        self.accountSource = accountSource
        self.totals = totals
    }
}

public struct UsageOverview: Sendable, Equatable {
    public let rangeFrom: String
    public let rangeTo: String
    public let timezone: String
    public let totalCostUsd: Double
    public let averagePerDayUsd: Double
    public let dailyUsd: [Double]
    public let dailyLabels: [String]
    public let billedBySubscription: Bool
    public let limits: [UsageLimitWindow]
    public let budgets: [UsageBudgetRow]
    public let warnPercent: Int
    public let totalTokens: Int?
    public let inputTokens: Int?
    public let outputTokens: Int?
    public let cacheReadTokens: Int?
    public let cacheWriteTokens: Int?
    public let costStatus: String?
    public let resolvedCostUsd: Double?
    public let fullDailyUsd: [Double]
    public let fullDailyTokens: [Int]
    public let fullDailyLabels: [String]
    public let providerSeries: [UsageSeriesBreakdown]
    public let modelSeries: [UsageSeriesBreakdown]
    public let providerSummaries: [UsageProviderAccountSummary]
    public let billingByProvider: [String: String]
    public let hasStaleWindows: Bool
    public let byAccount: [UsageAccountBucket]?
    public let dailyByAccount: [UsageDailyAccountRow]?
    package var dailyTotals: [String: UsageTokenTotalsSummary] = [:]
    package var unpricedTurns = 0

    package var costLabel: String {
        guard unpricedTurns > 0 else { return UsageFormat.usd(totalCostUsd) }
        let known = totalCostUsd > 0 ? "확인된 비용 \(UsageFormat.usd(totalCostUsd))" : "비용 미상"
        return "\(known) · 미산정 \(unpricedTurns)턴"
    }

    public var warnRemainingPercent: Int {
        min(100, max(0, 100 - warnPercent))
    }

    public var unpricedTurnCount: Int {
        unpricedTurns
    }

    public init(
        rangeFrom: String,
        rangeTo: String,
        timezone: String,
        totalCostUsd: Double,
        averagePerDayUsd: Double,
        dailyUsd: [Double],
        dailyLabels: [String],
        billedBySubscription: Bool,
        limits: [UsageLimitWindow],
        budgets: [UsageBudgetRow],
        warnPercent: Int = 85,
        totalTokens: Int? = nil,
        inputTokens: Int? = nil,
        outputTokens: Int? = nil,
        cacheReadTokens: Int? = nil,
        cacheWriteTokens: Int? = nil,
        costStatus: String? = nil,
        resolvedCostUsd: Double? = nil,
        fullDailyUsd: [Double] = [],
        fullDailyTokens: [Int] = [],
        fullDailyLabels: [String] = [],
        providerSeries: [UsageSeriesBreakdown] = [],
        modelSeries: [UsageSeriesBreakdown] = [],
        providerSummaries: [UsageProviderAccountSummary] = [],
        billingByProvider: [String: String] = [:],
        hasStaleWindows: Bool = false,
        byAccount: [UsageAccountBucket]? = nil,
        dailyByAccount: [UsageDailyAccountRow]? = nil
    ) {
        self.rangeFrom = rangeFrom
        self.rangeTo = rangeTo
        self.timezone = timezone
        self.totalCostUsd = totalCostUsd
        self.averagePerDayUsd = averagePerDayUsd
        self.dailyUsd = dailyUsd
        self.dailyLabels = dailyLabels
        self.billedBySubscription = billedBySubscription
        self.limits = limits
        self.budgets = budgets
        self.warnPercent = warnPercent
        self.totalTokens = totalTokens
        self.inputTokens = inputTokens
        self.outputTokens = outputTokens
        self.cacheReadTokens = cacheReadTokens
        self.cacheWriteTokens = cacheWriteTokens
        self.costStatus = costStatus
        self.resolvedCostUsd = resolvedCostUsd
        self.fullDailyUsd = fullDailyUsd
        self.fullDailyTokens = fullDailyTokens
        self.fullDailyLabels = fullDailyLabels
        self.providerSeries = providerSeries
        self.modelSeries = modelSeries
        self.providerSummaries = providerSummaries
        self.billingByProvider = billingByProvider
        self.hasStaleWindows = hasStaleWindows
        self.byAccount = byAccount
        self.dailyByAccount = dailyByAccount
    }
}

public enum UsageFormat {
    public static func usd(_ value: Double) -> String {
        let cents = (value * 100).rounded() / 100
        let whole = Int(cents)
        let fraction = Int(((cents - Double(whole)) * 100).rounded())
        var digits = String(whole)
        var grouped = ""
        while digits.count > 3 {
            grouped = "," + digits.suffix(3) + grouped
            digits = String(digits.dropLast(3))
        }
        return "$\(digits)\(grouped).\(String(format: "%02d", fraction))"
    }
}

public struct UsageState: Sendable, Equatable {
    public var overview: UsageOverview?
    public var isLoading: Bool
    public var errorMessage: String?

    public init(overview: UsageOverview? = nil, isLoading: Bool = false, errorMessage: String? = nil) {
        self.overview = overview
        self.isLoading = isLoading
        self.errorMessage = errorMessage
    }
}

public enum UsageIntent: Sendable, Equatable {
    case load
    case loaded(UsageOverview)
    case loadFailed(String)
    case resetForConnectionChange
}

public enum UsageEffect: Sendable, Equatable {
    case fetchUsage
}

public struct UsageReducer: MviReducer {
    public init() {}

    public func reduce(state: UsageState, intent: UsageIntent) -> ReduceResult<UsageState, UsageEffect> {
        var next = state
        switch intent {
        case .load:
            next.isLoading = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.fetchUsage])
        case .loaded(let overview):
            next.isLoading = false
            next.overview = overview
            return ReduceResult(state: next)
        case .resetForConnectionChange:
            return ReduceResult(state: UsageState())
        case .loadFailed(let message):
            next.isLoading = false
            next.errorMessage = message
            return ReduceResult(state: next)
        }
    }
}

// MARK: - Incident intake (장애 접수)

public struct IncidentDraftRow: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let contractId: String
    public let reasonCode: String
    public let status: String
    public let ownerRepo: String
    public let ownerRepoLabel: String
    public let occurrenceCount: Int
    public let linkedIssue: String?
    public let isPrivate: Bool

    public init(
        id: String,
        contractId: String,
        reasonCode: String,
        status: String,
        ownerRepo: String,
        ownerRepoLabel: String? = nil,
        occurrenceCount: Int,
        linkedIssue: String? = nil,
        isPrivate: Bool
    ) {
        self.id = id
        self.contractId = contractId
        self.reasonCode = reasonCode
        self.status = status
        self.ownerRepo = ownerRepo
        self.ownerRepoLabel = ownerRepoLabel ?? Self.formatOwnerRepo(ownerRepo)
        self.occurrenceCount = occurrenceCount
        self.linkedIssue = linkedIssue
        self.isPrivate = isPrivate
    }

    public static func formatOwnerRepo(_ raw: String) -> String {
        switch raw {
        case "core": return "agentflow-core"
        case "desk": return "agentflow-desk"
        case "both": return "agentflow-core · desk"
        case "": return "-"
        default: return raw
        }
    }

    public var statusLabelKo: String {
        if linkedIssue != nil {
            return "이슈 연결"
        }
        switch status {
        case "linked_issue", "issue_linked": return "이슈 연결"
        case "reported": return "신고"
        case "fix_pr", "fix_pr_open": return "수정 PR"
        case "awaiting_rollout", "awaiting_deploy": return "배포 확인 대기"
        case "confirmed": return "확인됨"
        case "investigating": return "조사 중"
        case "draft": return "초안"
        case "": return "미분류"
        default: return status
        }
    }
}

public struct IncidentOverview: Sendable, Equatable {
    public let sharedDrafts: [IncidentDraftRow]
    public let privateDrafts: [IncidentDraftRow]
    public let unobservedCount: Int
    public let envOnlyCount: Int
    public let publishSupported: Bool

    public init(
        sharedDrafts: [IncidentDraftRow],
        privateDrafts: [IncidentDraftRow],
        unobservedCount: Int,
        envOnlyCount: Int,
        publishSupported: Bool = false
    ) {
        self.sharedDrafts = sharedDrafts
        self.privateDrafts = privateDrafts
        self.unobservedCount = unobservedCount
        self.envOnlyCount = envOnlyCount
        self.publishSupported = publishSupported
    }
}

public struct IncidentsState: Sendable, Equatable {
    public var overview: IncidentOverview?
    public var isLoading: Bool
    public var errorMessage: String?

    public init(overview: IncidentOverview? = nil, isLoading: Bool = false, errorMessage: String? = nil) {
        self.overview = overview
        self.isLoading = isLoading
        self.errorMessage = errorMessage
    }
}

public enum IncidentsIntent: Sendable, Equatable {
    case load
    case loaded(IncidentOverview)
    case loadFailed(String)
    case resetForConnectionChange
}

public enum IncidentsEffect: Sendable, Equatable {
    case fetchIncidents
}

public struct IncidentsReducer: MviReducer {
    public init() {}

    public func reduce(state: IncidentsState, intent: IncidentsIntent) -> ReduceResult<IncidentsState, IncidentsEffect> {
        var next = state
        switch intent {
        case .load:
            next.isLoading = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.fetchIncidents])
        case .loaded(let overview):
            next.isLoading = false
            next.overview = overview
            return ReduceResult(state: next)
        case .resetForConnectionChange:
            return ReduceResult(state: IncidentsState())
        case .loadFailed(let message):
            next.isLoading = false
            next.errorMessage = message
            return ReduceResult(state: next)
        }
    }
}

/// Known server room orchestration modes, preserving any unknown mode string verbatim.
public enum RoomMode: Codable, Sendable, Equatable, Hashable {
    case coordinator
    case pipeline
    case standup
    case unknown(String)

    public init(rawValue: String) {
        let trimmed = rawValue.trimmingCharacters(in: .whitespacesAndNewlines)
        switch trimmed.lowercased() {
        case "coordinator":
            self = .coordinator
        case "pipeline":
            self = .pipeline
        case "standup":
            self = .standup
        default:
            self = .unknown(trimmed.isEmpty ? "coordinator" : trimmed)
        }
    }

    public var rawValue: String {
        switch self {
        case .coordinator: return "coordinator"
        case .pipeline: return "pipeline"
        case .standup: return "standup"
        case .unknown(let raw): return raw
        }
    }

    public var labelKo: String {
        switch self {
        case .coordinator: return "조율형"
        case .pipeline: return "순차 릴레이"
        case .standup: return "돌아가며 답변"
        case .unknown(let raw): return raw
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try container.decode(String.self)
        self = RoomMode(rawValue: raw)
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(rawValue)
    }
}

public enum RoomSenderRole: Codable, Sendable, Equatable, Hashable {
    case user
    case assistant
    case system
    case unknown(String)

    public init(rawValue: String) {
        let normalized = rawValue.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch normalized {
        case "user", "owner", "human":
            self = .user
        case "assistant", "bot":
            self = .assistant
        case "system":
            self = .system
        default:
            self = .unknown(normalized)
        }
    }

    public var rawValue: String {
        switch self {
        case .user: return "user"
        case .assistant: return "assistant"
        case .system: return "system"
        case .unknown(let raw): return raw
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try container.decode(String.self)
        self = RoomSenderRole(rawValue: raw)
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(rawValue)
    }
}

public struct RoomMemberDetail: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let botId: String
    public let ordinal: Int
    public let displayName: String?
    public let slug: String?
    public let role: String?
    public let provider: String?
    public let model: String?
    public let state: String?
    public let avatarSeed: String?

    public var id: String { botId }

    public init(
        botId: String,
        ordinal: Int = 0,
        displayName: String? = nil,
        slug: String? = nil,
        role: String? = nil,
        provider: String? = nil,
        model: String? = nil,
        state: String? = nil,
        avatarSeed: String? = nil
    ) {
        self.botId = botId
        self.ordinal = ordinal
        self.displayName = displayName
        self.slug = slug
        self.role = role
        self.provider = provider
        self.model = model
        self.state = state
        self.avatarSeed = avatarSeed
    }

    public var providerModelBadge: String? {
        let parts = [provider, model]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }
}

public struct RoomMessage: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let heldClientMessageId: String?
    public let messageId: String
    public let roomId: String
    public let senderRole: RoomSenderRole
    public let senderBotId: String?
    public let content: String
    public let hop: Int
    public let turnSeq: Int
    public let handoffTo: String?
    public let handoffSummary: String?
    public let inRoomHandoff: Bool
    public let qaRequestId: String?
    public let provider: String?
    public let model: String?
    public let status: String
    public let toolEvents: [BotToolActivity]
    public let createdAt: Date?
    public let contentRevision: Int?
    public let durationMs: Int?

    public var id: String { messageId }

    public init(
        messageId: String,
        roomId: String,
        senderRole: RoomSenderRole,
        senderBotId: String? = nil,
        content: String,
        hop: Int = 0,
        turnSeq: Int = 0,
        handoffTo: String? = nil,
        handoffSummary: String? = nil,
        inRoomHandoff: Bool = false,
        qaRequestId: String? = nil,
        provider: String? = nil,
        model: String? = nil,
        status: String = "done",
        toolEvents: [BotToolActivity] = [],
        createdAt: Date? = nil,
        contentRevision: Int? = nil,
        durationMs: Int? = nil,
        heldClientMessageId: String? = nil
    ) {
        self.heldClientMessageId = heldClientMessageId
        self.messageId = messageId
        self.roomId = roomId
        self.senderRole = senderRole
        self.senderBotId = senderBotId
        self.content = content
        self.hop = hop
        self.turnSeq = turnSeq
        self.handoffTo = handoffTo
        self.handoffSummary = handoffSummary
        self.inRoomHandoff = inRoomHandoff
        self.qaRequestId = qaRequestId
        self.provider = provider
        self.model = model
        self.status = status
        self.toolEvents = toolEvents
        self.createdAt = createdAt
        self.contentRevision = contentRevision
        self.durationMs = durationMs
    }

    public var isFailed: Bool {
        status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "failed"
    }

    public var durationBadgeKo: String? {
        guard let durationMs, durationMs > 0 else { return nil }
        let seconds = max(1, Int((Double(durationMs) / 1000.0).rounded()))
        return "\(seconds)초 소요"
    }

    public func withToolEvents(_ nextToolEvents: [BotToolActivity]) -> RoomMessage {
        withAuxiliaryFields(toolEvents: nextToolEvents, durationMs: durationMs)
    }

    public func withAuxiliaryFields(
        toolEvents nextToolEvents: [BotToolActivity],
        durationMs nextDurationMs: Int?
    ) -> RoomMessage {
        RoomMessage(
            messageId: messageId,
            roomId: roomId,
            senderRole: senderRole,
            senderBotId: senderBotId,
            content: content,
            hop: hop,
            turnSeq: turnSeq,
            handoffTo: handoffTo,
            handoffSummary: handoffSummary,
            inRoomHandoff: inRoomHandoff,
            qaRequestId: qaRequestId,
            provider: provider,
            model: model,
            status: status,
            toolEvents: nextToolEvents,
            createdAt: createdAt,
            contentRevision: contentRevision,
            durationMs: nextDurationMs,
            heldClientMessageId: heldClientMessageId
        )
    }

    public var isPassSignal: Bool {
        senderRole == .assistant
            && content.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "(pass)"
    }

    public var providerModelBadge: String? {
        let parts = [provider, model]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }
}

public struct RoomSummaryPatch: Sendable, Equatable, Hashable {
    public let roomId: String
    public let name: String?
    public let mode: String?
    public let state: String?
    public let turnOwner: String?
    public let turnSeq: Int?
    public let hopCount: Int?
    public let maxHops: Int?
    public let activeChainId: String?
    public let haltReason: String?
    public let members: [String]?
    public let workspacePath: String?
    public let workspaceLabel: String?

    public init(
        roomId: String,
        name: String? = nil,
        mode: String? = nil,
        state: String? = nil,
        turnOwner: String? = nil,
        turnSeq: Int? = nil,
        hopCount: Int? = nil,
        maxHops: Int? = nil,
        activeChainId: String? = nil,
        haltReason: String? = nil,
        members: [String]? = nil,
        workspacePath: String? = nil,
        workspaceLabel: String? = nil
    ) {
        self.roomId = roomId
        self.name = name
        self.mode = mode
        self.state = state
        self.turnOwner = turnOwner
        self.turnSeq = turnSeq
        self.hopCount = hopCount
        self.maxHops = maxHops
        self.activeChainId = activeChainId
        self.haltReason = haltReason
        self.members = members
        self.workspacePath = workspacePath
        self.workspaceLabel = workspaceLabel
    }
}

public enum DeskRoomEvent: Sendable, Equatable {
    case roomMessage(roomId: String, chainId: String?, state: String?, turnSeq: Int?, message: RoomMessage)
    case roomUpdated(RoomSummaryPatch)
    case roomCompleted(roomId: String, chainId: String?, state: String, turnSeq: Int?, hopCount: Int?)
    case roomHalted(roomId: String, state: String?, chainId: String?, reason: String?)
    case roomProgress(RoomProgressEvent)
    case resync(roomId: String)

    public var roomId: String {
        switch self {
        case .roomMessage(let roomId, _, _, _, _): return roomId
        case .roomUpdated(let patch): return patch.roomId
        case .roomCompleted(let roomId, _, _, _, _): return roomId
        case .roomHalted(let roomId, _, _, _): return roomId
        case .roomProgress(let progress): return progress.roomId
        case .resync(let roomId): return roomId
        }
    }
}

public enum RoomOwnerCardKind: String, Sendable, Equatable, Hashable, Codable {
    case askOwner = "ask_owner"
    case haltedLoop = "halted_loop"
    case haltedBudget = "halted_budget"
    case actionProposal = "action_proposal"
    case unknown = "unknown"

    public init(wireValue: String?) {
        let normalized = wireValue?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = Self(rawValue: normalized) ?? .unknown
    }

    public var labelKo: String {
        switch self {
        case .askOwner: return "확인 요청"
        case .haltedLoop: return "반복 중단"
        case .haltedBudget: return "예산 중단"
        case .actionProposal: return "다음 작업 제안"
        case .unknown: return "그룹 알림"
        }
    }
}

public enum RoomOwnerCardStatus: String, Sendable, Equatable, Hashable, Codable {
    case pending = "pending"
    case committed = "committed"
    case dismissed = "dismissed"
    case expired = "expired"

    public init(wireValue: String?) {
        let normalized = wireValue?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = Self(rawValue: normalized) ?? .pending
    }

    public var isSettled: Bool {
        self != .pending
    }

    public var labelKo: String {
        switch self {
        case .pending: return "대기 중"
        case .committed: return "실행됨"
        case .dismissed: return "취소됨"
        case .expired: return "만료됨"
        }
    }
}

public enum RoomCardActionKind: String, Sendable, Equatable, Hashable, Codable, CaseIterable {
    case saveResearchArtifact = "save_research_artifact"
    case generateWireframePreview = "generate_wireframe_preview"
    case startCodingNewBranch = "start_coding_new_branch"
    case createNewProject = "create_new_project"
    case continueWithBot = "continue_with_bot"
    case dismiss = "dismiss"

    public init?(wireValue: String?) {
        let normalized = wireValue?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self.init(rawValue: normalized)
    }

    public var labelKo: String {
        switch self {
        case .saveResearchArtifact: return "리서치 문서 저장"
        case .generateWireframePreview: return "와이어프레임 프리뷰 생성"
        case .startCodingNewBranch: return "새 브랜치로 코딩 시작"
        case .createNewProject: return "새 프로젝트 만들기"
        case .continueWithBot: return "담당 봇과 이어가기"
        case .dismiss: return "닫기"
        }
    }

    public var settledLabelKo: String {
        switch self {
        case .saveResearchArtifact: return "문서 저장 완료"
        case .generateWireframePreview: return "프리뷰 생성 완료"
        case .startCodingNewBranch: return "새 브랜치 작업 준비됨"
        case .createNewProject: return "새 프로젝트 준비됨"
        case .continueWithBot: return "1:1 대화로 이어감"
        case .dismiss: return "취소됨"
        }
    }
}

public enum RoomSendMode: String, Sendable, Equatable, Hashable, Codable, CaseIterable {
    case steer = "steer"
    case stopAndSend = "stop_and_send"
    case queue

    public var labelKo: String {
        switch self {
        case .steer: return "진행 중 방향 전달"
        case .stopAndSend: return "멈추고 새로 보내기"
        case .queue: return "대기열에 추가"
        }
    }
}

public enum RoomReplyTarget: Sendable, Equatable, Hashable {
    case auto
    case all
    case bot(botId: String, displayName: String)

    public var labelKo: String {
        switch self {
        case .auto:
            return "답장: 자동"
        case .all:
            return "답장: 모든 봇"
        case .bot(_, let displayName):
            let trimmed = displayName.trimmingCharacters(in: .whitespacesAndNewlines)
            return "답장: \(trimmed.isEmpty ? "봇" : trimmed)"
        }
    }

    public var targetBotId: String? {
        if case .bot(let botId, _) = self {
            let trimmed = botId.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? nil : trimmed
        }
        return nil
    }
}

public struct RoomOwnerCardOption: Identifiable, Sendable, Equatable, Hashable, Codable {
    public let optionId: String
    public let actionKind: RoomCardActionKind
    public let label: String
    public let description: String?
    public let botId: String?
    public let params: [String: String]
    public let claims: DecisionOptionClaims

    public var id: String { optionId }

    public init(
        optionId: String,
        actionKind: RoomCardActionKind,
        label: String,
        description: String? = nil,
        botId: String? = nil,
        params: [String: String] = [:],
        claims: DecisionOptionClaims = DecisionOptionClaims()
    ) {
        self.optionId = optionId
        self.actionKind = actionKind
        self.label = label
        self.description = description
        self.botId = botId
        self.params = params
        self.claims = claims
    }
}

public struct RoomOwnerCard: Identifiable, Sendable, Equatable, Hashable, Codable {
    public let cardId: String
    public let kind: RoomOwnerCardKind
    public let roomId: String
    public let chainId: String
    public let reason: String
    public let botId: String?
    public let prompt: String?
    public let status: RoomOwnerCardStatus
    public let optionsJson: String?
    public let options: [RoomOwnerCardOption]
    public let evidenceJson: String?
    public let decisionEvidence: DecisionCardEvidence
    public let evidenceState: RoomCardEvidenceState
    public let expiresAt: Date?
    public let committedAction: String?
    public let committedRef: String?
    public let createdAt: Date?
    public let seqOrder: Int

    public var id: String { cardId }

    public init(
        cardId: String,
        kind: RoomOwnerCardKind = .unknown,
        roomId: String = "",
        chainId: String = "",
        reason: String = "",
        botId: String? = nil,
        prompt: String? = nil,
        status: RoomOwnerCardStatus = .pending,
        optionsJson: String? = nil,
        options: [RoomOwnerCardOption] = [],
        evidenceJson: String? = nil,
        decisionEvidence: DecisionCardEvidence = DecisionCardEvidence(),
        evidenceState: RoomCardEvidenceState = .legacy,
        expiresAt: Date? = nil,
        committedAction: String? = nil,
        committedRef: String? = nil,
        createdAt: Date? = nil,
        seqOrder: Int = 0
    ) {
        self.cardId = cardId
        self.kind = kind
        self.roomId = roomId
        self.chainId = chainId
        self.reason = reason
        self.botId = botId
        self.prompt = prompt
        self.status = status
        self.optionsJson = optionsJson
        self.options = options
        self.evidenceJson = evidenceJson
        self.decisionEvidence = decisionEvidence
        self.evidenceState = evidenceState
        self.expiresAt = expiresAt
        self.committedAction = committedAction
        self.committedRef = committedRef
        self.createdAt = createdAt
        self.seqOrder = seqOrder
    }

    public func effectiveStatus(at now: Date) -> RoomOwnerCardStatus {
        guard status == .pending else { return status }
        if let expiresAt, now >= expiresAt {
            return .expired
        }
        return .pending
    }

    public var displayKindLabelKo: String {
        if kind == .haltedLoop && UserFacingCopy.isManualHaltReason(reason) {
            return "직접 멈춤"
        }
        return kind.labelKo
    }

    public var displayReasonKo: String? {
        if kind == .haltedLoop || kind == .haltedBudget {
            return UserFacingCopy.roomHaltReasonLabelKo(reason)
        }
        let written = reason.trimmingCharacters(in: .whitespacesAndNewlines)
        return written.isEmpty ? nil : written
    }

    public func isActionable(at now: Date) -> Bool {
        !effectiveStatus(at: now).isSettled
    }
}

public struct RoomCardCommitPrefill: Sendable, Equatable, Hashable {
    public let botId: String?
    public let displayName: String?
    public let prompt: String?
    public let projectId: String?
    public let projectName: String?
    public let branchName: String?
    public let task: String?
    public let name: String?
    public let slug: String?
    public let summary: String?
    public let starterPrompt: String?

    public init(
        botId: String? = nil,
        displayName: String? = nil,
        prompt: String? = nil,
        projectId: String? = nil,
        projectName: String? = nil,
        branchName: String? = nil,
        task: String? = nil,
        name: String? = nil,
        slug: String? = nil,
        summary: String? = nil,
        starterPrompt: String? = nil
    ) {
        self.botId = botId
        self.displayName = displayName
        self.prompt = prompt
        self.projectId = projectId
        self.projectName = projectName
        self.branchName = branchName
        self.task = task
        self.name = name
        self.slug = slug
        self.summary = summary
        self.starterPrompt = starterPrompt
    }
}

public struct RoomCardCommitExecution: Sendable, Equatable, Hashable {
    public let actionKind: RoomCardActionKind?
    public let targetSurface: String?
    public let requiresHumanConfirmation: Bool
    public let artifactPath: String?
    public let previewPath: String?
    public let title: String?
    public let prefill: RoomCardCommitPrefill?
    public let committedRef: String?
    public let delegated: Bool?
    public let afRunId: String?

    public init(
        actionKind: RoomCardActionKind? = nil,
        targetSurface: String? = nil,
        requiresHumanConfirmation: Bool = false,
        artifactPath: String? = nil,
        previewPath: String? = nil,
        title: String? = nil,
        prefill: RoomCardCommitPrefill? = nil,
        committedRef: String? = nil,
        delegated: Bool? = nil,
        afRunId: String? = nil
    ) {
        self.actionKind = actionKind
        self.targetSurface = targetSurface
        self.requiresHumanConfirmation = requiresHumanConfirmation
        self.artifactPath = artifactPath
        self.previewPath = previewPath
        self.title = title
        self.prefill = prefill
        self.committedRef = committedRef
        self.delegated = delegated
        self.afRunId = afRunId
    }

    public var isAfDelegated: Bool {
        guard delegated == true, let runId = afRunId?.trimmingCharacters(in: .whitespacesAndNewlines) else {
            return false
        }
        return !runId.isEmpty
    }

    public func resolvedBotId(fallbackBotId: String? = nil) -> String? {
        if let fromPrefill = prefill?.botId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !fromPrefill.isEmpty
        {
            return fromPrefill
        }
        if let ref = committedRef?.trimmingCharacters(in: .whitespacesAndNewlines),
           ref.hasPrefix("bot:")
        {
            let stripped = String(ref.dropFirst(4)).trimmingCharacters(in: .whitespacesAndNewlines)
            if !stripped.isEmpty { return stripped }
        }
        if let fallback = fallbackBotId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !fallback.isEmpty
        {
            return fallback
        }
        return nil
    }

    public var settledFeedbackKo: String {
        if isAfDelegated, let runId = afRunId?.trimmingCharacters(in: .whitespacesAndNewlines) {
            return "새 브랜치 코딩 작업(\(runId))을 시작했습니다."
        }
        switch actionKind {
        case .saveResearchArtifact:
            return "리서치 문서를 저장했습니다."
        case .generateWireframePreview:
            return "와이어프레임 프리뷰를 생성했습니다."
        case .startCodingNewBranch:
            return "새 브랜치 작업 초안을 준비했습니다. 데스크톱에서 최종 확인 후 시작하세요."
        case .createNewProject:
            return "새 프로젝트 초안을 준비했습니다. 데스크톱에서 최종 확인 후 생성하세요."
        case .continueWithBot:
            return "담당 봇과의 1:1 대화로 이동합니다."
        case .dismiss:
            return "제안 카드를 닫았습니다."
        case nil:
            return "카드 작업을 처리했습니다."
        }
    }
}

public struct RoomCardCommitResult: Sendable, Equatable, Hashable {
    public let room: RoomSummary
    public let execution: RoomCardCommitExecution?

    public init(room: RoomSummary, execution: RoomCardCommitExecution? = nil) {
        self.room = room
        self.execution = execution
    }

    public var delegated: Bool? {
        execution?.delegated
    }

    public var afRunId: String? {
        execution?.afRunId
    }
}

public struct RoomMessagesPage: Sendable, Equatable, Hashable {
    public let roomId: String
    public let messages: [RoomMessage]
    public let hasMore: Bool
    public let nextBeforeSeq: String?
    public let totalCount: Int?

    public init(
        roomId: String,
        messages: [RoomMessage],
        hasMore: Bool = false,
        nextBeforeSeq: String? = nil,
        totalCount: Int? = nil
    ) {
        self.roomId = roomId
        self.messages = messages
        self.hasMore = hasMore
        self.nextBeforeSeq = nextBeforeSeq
        self.totalCount = totalCount
    }
}

public struct RoomComposerDraft: Sendable, Equatable, Hashable {
    public var composerText: String
    public var replyTarget: RoomReplyTarget
    public var attachments: [ChatAttachmentDraft]

    public init(
        composerText: String = "",
        replyTarget: RoomReplyTarget = .auto,
        attachments: [ChatAttachmentDraft] = []
    ) {
        self.composerText = composerText
        self.replyTarget = replyTarget
        self.attachments = attachments
    }

    public var isEmpty: Bool {
        composerText.isEmpty && replyTarget == .auto && attachments.isEmpty
    }
}

public struct RoomBotHandoff: Sendable, Equatable, Hashable {
    public let botId: String
    public let displayName: String?
    public let prompt: String?

    public init(botId: String, displayName: String? = nil, prompt: String? = nil) {
        self.botId = botId
        self.displayName = displayName
        self.prompt = prompt
    }
}

public struct RoomSummary: Identifiable, Sendable, Equatable, Hashable {
    public var replyProgress: RoomReplyProgress?
    public let id: String
    public let name: String
    public let mode: String
    public let coordinatorBotId: String?
    public let state: String
    public let turnOwner: String?
    public let turnSeq: Int
    public let hopCount: Int
    public let maxHops: Int
    public let standupNextIndex: Int
    public let policyEpoch: Int
    public let taint: Int
    public let starterPrompt: String?
    public let haltReason: String?
    public private(set) var activeChainId: String?
    public let interruptRequested: Bool
    public let inRoomHandoff: Bool
    public let memberCount: Int
    public let members: [String]
    public let memberDetails: [RoomMemberDetail]
    public let messages: [RoomMessage]
    public private(set) var activeChainTokensUsed: Int
    public private(set) var activeChainTokenBudget: Int
    public let ownerCards: [RoomOwnerCard]
    public let workspacePath: String?
    public let workspaceLabel: String?

    public init(
        id: String,
        name: String,
        mode: String,
        state: String,
        memberCount: Int,
        maxHops: Int,
        coordinatorBotId: String? = nil,
        turnOwner: String? = nil,
        turnSeq: Int = 0,
        hopCount: Int = 0,
        standupNextIndex: Int = 0,
        policyEpoch: Int = 1,
        taint: Int = 0,
        starterPrompt: String? = nil,
        haltReason: String? = nil,
        activeChainId: String? = nil,
        interruptRequested: Bool = false,
        inRoomHandoff: Bool = false,
        members: [String] = [],
        memberDetails: [RoomMemberDetail] = [],
        messages: [RoomMessage] = [],
        activeChainTokensUsed: Int = 0,
        activeChainTokenBudget: Int = 0,
        ownerCards: [RoomOwnerCard] = [],
        workspacePath: String? = nil,
        workspaceLabel: String? = nil
    ) {
        self.id = id
        self.name = name
        self.mode = mode
        self.coordinatorBotId = coordinatorBotId
        self.state = state
        self.turnOwner = turnOwner
        self.turnSeq = turnSeq
        self.hopCount = hopCount
        self.maxHops = maxHops
        self.standupNextIndex = standupNextIndex
        self.policyEpoch = policyEpoch
        self.taint = taint
        self.starterPrompt = starterPrompt
        self.haltReason = haltReason
        self.activeChainId = activeChainId
        self.interruptRequested = interruptRequested
        self.inRoomHandoff = inRoomHandoff
        self.memberCount = max(memberCount, max(members.count, memberDetails.count))
        self.members = members
        self.memberDetails = memberDetails
        self.messages = messages
        self.activeChainTokensUsed = max(0, activeChainTokensUsed)
        self.activeChainTokenBudget = max(0, activeChainTokenBudget)
        self.ownerCards = ownerCards
        self.workspacePath = workspacePath
        self.workspaceLabel = workspaceLabel
    }

    public var displayWorkspaceLabel: String? {
        if let label = workspaceLabel?.trimmingCharacters(in: .whitespacesAndNewlines), !label.isEmpty {
            return label
        }
        if let path = workspacePath?.trimmingCharacters(in: .whitespacesAndNewlines), !path.isEmpty {
            let basename = path.split(separator: "/").last.map(String.init) ?? ""
            return basename.isEmpty ? nil : basename
        }
        return nil
    }

    public var roomMode: RoomMode {
        RoomMode(rawValue: mode)
    }

    public var normalizedState: String {
        state.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
    }

    public var isActive: Bool {
        switch normalizedState {
        case "ACTIVE", "RUNNING", "TURN_ACTIVE", "ROUTING", "AWAITING_OWNER":
            return true
        default:
            return false
        }
    }

    public var isCompleted: Bool {
        normalizedState == "COMPLETED"
    }

    public var isHalted: Bool {
        normalizedState.hasPrefix("HALTED")
            || normalizedState == "STOPPED"
            || normalizedState == "PAUSED"
            || normalizedState == "ESTOPPED"
    }

    public var isManualHalt: Bool {
        isHalted && UserFacingCopy.isManualHaltReason(haltReason)
    }

    public var isHaltedBudget: Bool {
        normalizedState == "HALTED_BUDGET"
    }

    public var isHaltedLoop: Bool {
        normalizedState == "HALTED_LOOP"
    }

    public var isEstopped: Bool {
        normalizedState == "ESTOPPED"
    }

    public var isArchived: Bool {
        normalizedState == "ARCHIVED" || normalizedState == "CLOSED"
    }

    var replyChainId: String? { activeChainId ?? replyProgress?.chainId }

    public func preservingCompletion(from newer: RoomSummary, usageReceived: Bool) -> RoomSummary? {
        guard id == newer.id, newer.isCompleted else { return nil }
        guard turnSeq <= newer.turnSeq else { return self }
        if let incoming = replyChainId, let completed = newer.replyChainId, incoming != completed {
            return nil
        }
        var merged = applying(RoomSummaryPatch(
            roomId: id, state: newer.state, turnSeq: newer.turnSeq,
            hopCount: newer.hopCount, activeChainId: newer.activeChainId
        ))
        merged.activeChainId = newer.activeChainId
        merged.replyProgress = newer.replyProgress
        if !usageReceived, merged.replyProgress == nil, isCompleted, turnSeq == newer.turnSeq,
           let chain = newer.replyChainId, let evidence = replyProgress, evidence.matches(chain) {
            merged.replyProgress = evidence
        }
        merged.refreshCompletedUsage(from: newer)
        return merged
    }

    mutating func refreshCompletedUsage(from snapshot: RoomSummary) {
        guard isCompleted, snapshot.isCompleted, id == snapshot.id,
              activeChainId == snapshot.activeChainId, turnSeq == snapshot.turnSeq,
              snapshot.hasTokenBudget else { return }
        activeChainTokensUsed = snapshot.activeChainTokensUsed
        activeChainTokenBudget = snapshot.activeChainTokenBudget
    }

    public var hasTokenBudget: Bool {
        activeChainTokenBudget > 0
    }

    public var canResume: Bool {
        isHaltedBudget || isHaltedLoop
    }

    public func pendingAskOwnerCard(at now: Date) -> RoomOwnerCard? {
        ownerCards.last { $0.kind == .askOwner && $0.isActionable(at: now) }
    }

    public var statusTone: StatusTone {
        if isHalted { return .failed }
        if isArchived { return .idle }
        return .done
    }

    public var canSendMessage: Bool {
        !isHalted && !isArchived
    }

    public func isActiveMemberBot(_ botId: String) -> Bool {
        let cleanId = botId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanId.isEmpty else { return false }
        let rosterIds = Set(members).union(memberDetails.map(\.botId))
        guard !rosterIds.isEmpty else { return true }
        guard rosterIds.contains(cleanId) else { return false }
        if let detail = memberDetails.first(where: { $0.botId == cleanId }),
           let rawState = detail.state?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !rawState.isEmpty
        {
            return rawState == "active"
        }
        return true
    }

    public var metaLine: String {
        "구성원 \(memberCount)명 · \(roomMode.labelKo) · \(UserFacingCopy.roomStateLabelKo(state, haltReason: haltReason))"
    }

    public func applying(_ patch: RoomSummaryPatch) -> RoomSummary {
        let nextMembers = patch.members ?? members
        let nextCount = patch.members?.count ?? memberCount
        let nextDetails: [RoomMemberDetail]
        if let patchedMembers = patch.members {
            let existingById = Dictionary(uniqueKeysWithValues: memberDetails.map { ($0.botId, $0) })
            nextDetails = patchedMembers.enumerated().map { idx, botId in
                if let existing = existingById[botId] {
                    return RoomMemberDetail(
                        botId: existing.botId,
                        ordinal: idx,
                        displayName: existing.displayName,
                        slug: existing.slug,
                        role: existing.role,
                        provider: existing.provider,
                        model: existing.model,
                        state: existing.state
                    )
                }
                return RoomMemberDetail(botId: botId, ordinal: idx)
            }
        } else {
            nextDetails = memberDetails
        }
        return RoomSummary(
            id: id,
            name: patch.name ?? name,
            mode: patch.mode ?? mode,
            state: patch.state ?? state,
            memberCount: nextCount,
            maxHops: patch.maxHops ?? maxHops,
            coordinatorBotId: coordinatorBotId,
            turnOwner: patch.turnOwner ?? turnOwner,
            turnSeq: patch.turnSeq ?? turnSeq,
            hopCount: patch.hopCount ?? hopCount,
            standupNextIndex: standupNextIndex,
            policyEpoch: policyEpoch,
            taint: taint,
            starterPrompt: starterPrompt,
            haltReason: patch.haltReason ?? haltReason,
            activeChainId: patch.activeChainId ?? activeChainId,
            interruptRequested: interruptRequested,
            inRoomHandoff: inRoomHandoff,
            members: nextMembers,
            memberDetails: nextDetails,
            messages: messages,
            activeChainTokensUsed: activeChainTokensUsed,
            activeChainTokenBudget: activeChainTokenBudget,
            ownerCards: ownerCards,
            workspacePath: patch.workspacePath ?? workspacePath,
            workspaceLabel: patch.workspaceLabel ?? workspaceLabel
        )
    }

    public func appendingMessage(
        _ message: RoomMessage,
        state nextState: String? = nil,
        turnSeq nextTurnSeq: Int? = nil,
        chainId nextChainId: String? = nil
    ) -> RoomSummary {
        var nextMessages = messages
        if let idx = nextMessages.firstIndex(where: { $0.messageId == message.messageId }) {
            nextMessages[idx] = BotMessageMergePolicy.pick(local: nextMessages[idx], incoming: message)
        } else {
            nextMessages.append(message)
        }
        return RoomSummary(
            id: id,
            name: name,
            mode: mode,
            state: nextState ?? state,
            memberCount: memberCount,
            maxHops: maxHops,
            coordinatorBotId: coordinatorBotId,
            turnOwner: turnOwner,
            turnSeq: nextTurnSeq ?? max(turnSeq, message.turnSeq),
            hopCount: max(hopCount, message.hop),
            standupNextIndex: standupNextIndex,
            policyEpoch: policyEpoch,
            taint: taint,
            starterPrompt: starterPrompt,
            haltReason: haltReason,
            activeChainId: nextChainId ?? activeChainId,
            interruptRequested: interruptRequested,
            inRoomHandoff: inRoomHandoff || message.inRoomHandoff,
            members: members,
            memberDetails: memberDetails,
            messages: nextMessages,
            activeChainTokensUsed: activeChainTokensUsed,
            activeChainTokenBudget: activeChainTokenBudget,
            ownerCards: ownerCards,
            workspacePath: workspacePath,
            workspaceLabel: workspaceLabel
        )
    }

    public func withMessages(_ nextMessages: [RoomMessage]) -> RoomSummary {
        copying(messages: nextMessages, membership: self)
    }

    public func preservingMembers(from source: RoomSummary) -> RoomSummary {
        guard id == source.id, turnSeq == source.turnSeq else { return self }
        return copying(messages: messages, membership: source)
    }

    func preservingDetail(from latest: RoomSummary) -> RoomSummary {
        guard id == latest.id, turnSeq == latest.turnSeq else { return self }
        return copying(messages: messages, membership: latest, cards: latest.ownerCards)
    }

    func settling(cardId: String, status settledStatus: RoomOwnerCardStatus) -> RoomSummary {
        let updatedCards = ownerCards.map { card in
            guard card.cardId == cardId else { return card }
            return RoomOwnerCard(
                cardId: card.cardId,
                kind: card.kind,
                roomId: card.roomId,
                chainId: card.chainId,
                reason: card.reason,
                botId: card.botId,
                prompt: card.prompt,
                status: settledStatus,
                optionsJson: card.optionsJson,
                options: card.options,
                evidenceJson: card.evidenceJson,
                decisionEvidence: card.decisionEvidence,
                evidenceState: card.evidenceState,
                expiresAt: card.expiresAt,
                committedAction: card.committedAction,
                committedRef: card.committedRef,
                createdAt: card.createdAt,
                seqOrder: card.seqOrder
            )
        }
        return copying(messages: messages, membership: self, cards: updatedCards)
    }

    func settling(cardId: String, from response: RoomSummary? = nil) -> RoomSummary {
        if let response, response.id != id { return self }
        guard ownerCards.contains(where: { $0.cardId == cardId && !$0.status.isSettled }) else { return self }
        let settled = response?.ownerCards.first { $0.cardId == cardId && $0.status.isSettled }
        let cards = ownerCards.compactMap { $0.cardId == cardId ? settled : $0 }
        return copying(messages: messages, membership: self, cards: cards)
    }

    private func copying(messages nextMessages: [RoomMessage], membership: RoomSummary, cards: [RoomOwnerCard]? = nil) -> RoomSummary {
        var updated = RoomSummary(
            id: id,
            name: membership.name,
            mode: membership.mode,
            state: state,
            memberCount: membership.memberCount,
            maxHops: maxHops,
            coordinatorBotId: membership.coordinatorBotId,
            turnOwner: turnOwner,
            turnSeq: turnSeq,
            hopCount: hopCount,
            standupNextIndex: standupNextIndex,
            policyEpoch: policyEpoch,
            taint: taint,
            starterPrompt: starterPrompt,
            haltReason: haltReason,
            activeChainId: activeChainId,
            interruptRequested: interruptRequested,
            inRoomHandoff: inRoomHandoff,
            members: membership.members,
            memberDetails: membership.memberDetails,
            messages: nextMessages,
            activeChainTokensUsed: activeChainTokensUsed,
            activeChainTokenBudget: activeChainTokenBudget,
            ownerCards: cards ?? ownerCards,
            workspacePath: workspacePath,
            workspaceLabel: workspaceLabel
        )
        updated.replyProgress = replyProgress
        return updated
    }

    public func prependingOlderMessages(_ older: [RoomMessage]) -> RoomSummary {
        guard !older.isEmpty else { return self }
        var byId: [String: RoomMessage] = [:]
        var orderedIds: [String] = []
        for msg in older {
            if let existing = byId[msg.messageId] {
                byId[msg.messageId] = BotMessageMergePolicy.pick(local: existing, incoming: msg)
            } else {
                orderedIds.append(msg.messageId)
                byId[msg.messageId] = msg
            }
        }
        for msg in messages {
            if let existing = byId[msg.messageId] {
                byId[msg.messageId] = BotMessageMergePolicy.pick(local: existing, incoming: msg)
            } else {
                orderedIds.append(msg.messageId)
                byId[msg.messageId] = msg
            }
        }
        let merged = orderedIds.enumerated().compactMap { idx, id -> (Int, RoomMessage)? in
            guard let msg = byId[id] else { return nil }
            return (idx, msg)
        }.sorted { lhs, rhs in
            if lhs.1.turnSeq != rhs.1.turnSeq { return lhs.1.turnSeq < rhs.1.turnSeq }
            let lDate = lhs.1.createdAt ?? .distantPast
            let rDate = rhs.1.createdAt ?? .distantPast
            if lDate != rDate { return lDate < rDate }
            return lhs.0 < rhs.0
        }.map(\.1)
        return withMessages(merged)
    }

    public func mergingMessages(from previous: [RoomMessage]) -> RoomSummary {
        guard !previous.isEmpty else { return self }
        var byId: [String: RoomMessage] = [:]
        var orderedIds: [String] = []
        for msg in previous {
            if byId[msg.messageId] == nil {
                orderedIds.append(msg.messageId)
            }
            byId[msg.messageId] = msg
        }
        for candidate in messages {
            if let existing = byId[candidate.messageId] {
                byId[candidate.messageId] = BotMessageMergePolicy.pick(local: existing, incoming: candidate)
            } else {
                orderedIds.append(candidate.messageId)
                byId[candidate.messageId] = candidate
            }
        }
        let merged = orderedIds.compactMap { byId[$0] }.sorted { lhs, rhs in
            if lhs.turnSeq != rhs.turnSeq { return lhs.turnSeq < rhs.turnSeq }
            let lDate = lhs.createdAt ?? .distantPast
            let rDate = rhs.createdAt ?? .distantPast
            if lDate != rDate { return lDate < rDate }
            return lhs.messageId < rhs.messageId
        }
        return withMessages(merged)
    }
}

/// Resolves `@bot` mention queries and target bot IDs against a room's member roster.
public enum RoomMentionParser {
    public struct MentionCandidate: Identifiable, Sendable, Equatable, Hashable {
        public let botId: String
        public let slug: String
        public let displayName: String

        public var id: String { botId }

        public init(botId: String, slug: String, displayName: String) {
            self.botId = botId
            self.slug = slug
            self.displayName = displayName
        }

        public var insertToken: String {
            let preferred = slug.trimmingCharacters(in: .whitespacesAndNewlines)
            return preferred.isEmpty ? displayName : preferred
        }
    }

    /// Extracts an active trailing `@query` token at the end of the composer string.
    public static func activeQuery(in text: String) -> String? {
        guard let atIndex = text.lastIndex(of: "@") else { return nil }
        if atIndex > text.startIndex {
            let before = text[text.index(before: atIndex)]
            if !before.isWhitespace && !before.isNewline {
                return nil
            }
        }
        let after = text[text.index(after: atIndex)...]
        if after.contains(where: { $0.isWhitespace || $0.isNewline }) {
            return nil
        }
        return String(after)
    }

    /// Filters mention candidates matching the active `@query`.
    public static func matchingCandidates(
        for query: String,
        candidates: [MentionCandidate]
    ) -> [MentionCandidate] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !needle.isEmpty else { return candidates }
        return candidates.filter { candidate in
            candidate.slug.lowercased().contains(needle)
                || candidate.displayName.lowercased().contains(needle)
                || candidate.botId.lowercased().contains(needle)
        }
    }

    private static let particles = [
        "님에게", "님께", "님은", "님이", "에게", "에서", "으로", "한테", "이랑",
        "님", "씨", "야", "아", "을", "를", "이", "가", "은", "는", "에", "로", "와", "과", "도", "만", "께", "의", "랑"
    ]

    private static func isPrefixBoundary(_ ch: Character) -> Bool {
        ch.isWhitespace || "([\"'“‘「『".contains(ch)
    }

    private static func isSuffixBoundary(_ ch: Character) -> Bool {
        if ch.isWhitespace { return true }
        if ch.isASCII, ch.isPunctuation || ch.isSymbol { return !"_-@".contains(ch) }
        return "。、，！？：；…—–·”’）」』〉》".contains(ch)
    }

    private static func endsMention(_ rest: Substring) -> Bool {
        guard let first = rest.first, !isSuffixBoundary(first) else { return true }
        return particles.contains { particle in
            guard rest.hasPrefix(particle) else { return false }
            return rest.dropFirst(particle.count).first.map(isSuffixBoundary) ?? true
        }
    }

    public static func containsMention(slug: String, in text: String) -> Bool {
        let token = "@" + slug
        var searchStart = text.startIndex
        while let found = text.range(of: token, options: .caseInsensitive, range: searchStart..<text.endIndex) {
            let prefixOk = found.lowerBound == text.startIndex || isPrefixBoundary(text[text.index(before: found.lowerBound)])
            if prefixOk && endsMention(text[found.upperBound...]) { return true }
            searchStart = text.index(after: found.lowerBound)
        }
        return false
    }

    /// Replaces a trailing `@query` (or appends `@token `) with the chosen bot mention.
    public static func applyMention(token: String, to text: String) -> String {
        let cleanToken = token.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanToken.isEmpty else { return text }
        if activeQuery(in: text) != nil, let atIndex = text.lastIndex(of: "@") {
            let prefix = String(text[..<atIndex])
            return "\(prefix)@\(cleanToken) "
        }
        if text.isEmpty {
            return "@\(cleanToken) "
        }
        let needsSpace = !(text.last?.isWhitespace ?? false)
        return needsSpace ? "\(text) @\(cleanToken) " : "\(text)@\(cleanToken) "
    }
}

// MARK: - Paired devices

public struct PairedDevice: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let label: String
    /// Nil when the server sent no last-seen time.
    public let lastSeenAt: Date?
    public let isCurrent: Bool
    /// The server's scope word (`mobile:standard` / `mobile:readonly`); nil when not sent.
    public let scope: String?
    /// The server's `biometricKeyRegistered`; nil when the server did not report it.
    public let biometricKeyRegistered: Bool?
    public let projectIds: [String]?

    public init(id: String, label: String, lastSeenAt: Date?, isCurrent: Bool, scope: String? = nil, biometricKeyRegistered: Bool? = nil, projectIds: [String]? = nil) {
        self.biometricKeyRegistered = biometricKeyRegistered
        self.projectIds = projectIds
        self.id = id
        self.label = label
        self.lastSeenAt = lastSeenAt
        self.isCurrent = isCurrent
        self.scope = scope
    }

    /// Short Korean label for the scope; an unknown word is shown as the server sent it.
    public var scopeLabel: String? {
        guard let scope else { return nil }
        switch MobileScope(rawValue: scope) {
        case .standard?: return "승인·검토"
        case .readonly?: return "보기 전용"
        case nil: return "권한 확인 필요"
        }
    }
}

/// Which push providers the Desk has configured. When both are off the phone is never pushed.
public struct ServerPushStatus: Sendable, Equatable, Hashable {
    public let apns: Bool
    public let fcm: Bool

    public init(apns: Bool, fcm: Bool) {
        self.apns = apns
        self.fcm = fcm
    }
}

public struct DeviceDirectory: Sendable, Equatable {
    public let devices: [PairedDevice]
    public let push: ServerPushStatus

    public init(devices: [PairedDevice], push: ServerPushStatus) {
        self.devices = devices
        self.push = push
    }
}

/// What the Desk says about itself before any token is sent to it.
public struct HostEnvironment: Sendable, Equatable {
    public let environmentId: String?
    public let serverVersion: String?
    /// Nil when the host did not report an `af` version.
    public let afVersion: String?

    public init(environmentId: String?, serverVersion: String?, afVersion: String?) {
        self.environmentId = environmentId
        self.serverVersion = serverVersion
        self.afVersion = afVersion
    }
}

// MARK: - Run evidence (증거)

public struct VisualEvidenceItem: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let kind: String
    public let mimeType: String
    public let sha256: String
    public let capturedAt: String
    /// The QA evidence record the artifact belongs to; the image route is keyed by it.
    public let evidenceId: String

    public init(id: String, kind: String, mimeType: String, sha256: String, capturedAt: String, evidenceId: String) {
        self.id = id
        self.evidenceId = evidenceId
        self.kind = kind
        self.mimeType = mimeType
        self.sha256 = sha256
        self.capturedAt = capturedAt
    }

    public var shaPrefix: String { String(sha256.prefix(8)) }
}

public struct RunEvidence: Sendable, Equatable {
    public let runId: String
    public let projectId: String
    public let title: String
    public let cardState: CardState
    public let diffFiles: [DiffFile]
    public let visualItems: [VisualEvidenceItem]
    public let pullRequest: RunPullRequest?
    public let actions: [RunAction]
    public let sessionId: String?
    public let diffUnavailableReason: String?
    public let riskBriefing: DiffRiskBriefing?

    public init(
        runId: String,
        projectId: String,
        title: String,
        cardState: CardState,
        diffFiles: [DiffFile],
        visualItems: [VisualEvidenceItem],
        pullRequest: RunPullRequest?,
        actions: [RunAction],
        sessionId: String? = nil,
        diffUnavailableReason: String? = nil,
        riskBriefing: DiffRiskBriefing? = nil
    ) {
        self.runId = runId
        self.projectId = projectId
        self.title = title
        self.cardState = cardState
        self.diffFiles = diffFiles
        self.visualItems = visualItems
        self.pullRequest = pullRequest
        self.actions = actions
        self.sessionId = sessionId
        self.diffUnavailableReason = diffUnavailableReason
        self.riskBriefing = riskBriefing
    }

    public var isRunDoneVerified: Bool {
        switch cardState {
        case .readyToMerge, .prOpen, .merged: return true
        default: return false
        }
    }

    public var verificationStatusLabelKo: String {
        isRunDoneVerified ? UserFacingCopy.verifiedCompleteLabel : UserFacingCopy.awaitingVerificationLabel
    }

    public var totalAdditions: Int { diffFiles.reduce(0) { $0 + $1.additions } }
    public var totalDeletions: Int { diffFiles.reduce(0) { $0 + $1.deletions } }
}

public enum DiffLayout: String, Sendable, Equatable, CaseIterable {
    case unified = "Unified"
    case split = "Split"
}

public struct ActionResult: Sendable, Equatable {
    public let exitCode: Int
    public let stderr: String

    public init(exitCode: Int, stderr: String) {
        self.exitCode = exitCode
        self.stderr = stderr
    }

    public var afExit: AfExitCode? { AfExitCode(rawValue: exitCode) }
    public var awaitsChange: Bool { afExit == .completed || afExit == .cleanupPending || afExit == .remoteUnreachable }
}

public struct EvidenceState: Sendable, Equatable {
    public var card: BoardCard?
    public var evidence: RunEvidence?
    public var layout: DiffLayout
    public var isLoading: Bool
    public var errorMessage: String?
    public var attempts: [String: RunActionAttempt]
    public var generation: Int

    public init(
        card: BoardCard? = nil,
        evidence: RunEvidence? = nil,
        layout: DiffLayout = .unified,
        isLoading: Bool = false,
        errorMessage: String? = nil,
        attempts: [String: RunActionAttempt] = [:],
        generation: Int = 0
    ) {
        self.card = card
        self.evidence = evidence
        self.layout = layout
        self.isLoading = isLoading
        self.errorMessage = errorMessage
        self.attempts = attempts
        self.generation = generation
    }

    public var runId: String? {
        card?.runId ?? evidence?.runId
    }

    public var attempt: RunActionAttempt? { runId.flatMap { attempts[$0] } }
    public var lastResult: ActionResult? { attempt?.result }
    public var actionError: String? { attempt?.error }
}

public enum EvidenceIntent: Sendable, Equatable {
    case open(BoardCard)
    case reread
    case loaded(RunEvidence, generation: Int)
    case loadFailed(String, generation: Int)
    case setLayout(DiffLayout)
    case perform(RunAction, answer: RunActionAnswer = RunActionAnswer())
    case performed(run: String, ActionResult)
    case performFailed(run: String, message: String, awaitsChange: Bool, isOutcomeUnknown: Bool)
    case resetForConnectionChange
}

public enum EvidenceEffect: Sendable, Equatable {
    case fetchEvidence(project: String, run: String, state: CardState, title: String, generation: Int, delaySeconds: Int = 0)
    case runAction(project: String, run: String, action: RunAction, answer: RunActionAnswer = RunActionAnswer())
}

public struct EvidenceReducer: MviReducer {
    public init() {}

    public func reduce(state: EvidenceState, intent: EvidenceIntent) -> ReduceResult<EvidenceState, EvidenceEffect> {
        var next = state
        switch intent {
        case .open(let card):
            guard case .afRun = card.origin else { return ReduceResult(state: next) }
            next = EvidenceState(
                card: card, layout: state.layout, attempts: state.attempts, generation: state.generation
            )
            if let left = state.runId, state.attempts[left]?.isWaiting == false { next.attempts[left] = nil }
            return Self.fetching(next)
        case .reread:
            guard !next.isLoading else { return ReduceResult(state: next) }
            next.errorMessage = nil
            return Self.fetching(next)
        case .loaded(let evidence, let generation):
            guard generation == next.generation, evidence.runId == next.runId else { return ReduceResult(state: next) }
            next.isLoading = false
            next.errorMessage = nil
            next.evidence = evidence
            switch next.attempt?.phase {
            case .confirming(let readsLeft)? where next.attempt?.isReflected(in: evidence) == false:
                return Self.confirming(next, run: evidence.runId, readsLeft: readsLeft)
            case .confirming?, .unconfirmed?:
                next.attempts[evidence.runId]?.phase = .finished
                if next.attempts[evidence.runId]?.outcomeUnknown == true {
                    next.attempts[evidence.runId]?.error = nil
                    next.attempts[evidence.runId]?.outcomeUnknown = false
                }
            case .sending?, .finished?, nil:
                break
            }
            return ReduceResult(state: next)
        case .loadFailed(let message, let generation):
            guard generation == next.generation else { return ReduceResult(state: next) }
            next.isLoading = false
            next.errorMessage = message
            if let run = next.runId, case .confirming(let readsLeft)? = next.attempt?.phase {
                return Self.confirming(next, run: run, readsLeft: readsLeft)
            }
            return ReduceResult(state: next)
        case .setLayout(let layout):
            next.layout = layout
            return ReduceResult(state: next)
        case .perform(let action, let answer):
            guard let evidence = next.evidence, next.attempt?.isWaiting != true else {
                return ReduceResult(state: next)
            }
            next.attempts[evidence.runId] = RunActionAttempt(action: action, cardState: evidence.cardState)
            return ReduceResult(
                state: next,
                effects: [.runAction(project: evidence.projectId, run: evidence.runId, action: action, answer: answer)]
            )
        case .performed(let run, let result):
            guard next.attempts[run]?.phase == .sending else { return ReduceResult(state: next) }
            next.attempts[run]?.result = result
            next.attempts[run]?.outcomeUnknown = result.afExit == .remoteUnreachable
            return Self.answered(next, run: run, awaitsChange: result.awaitsChange)
        case .performFailed(let run, let message, let awaitsChange, let isOutcomeUnknown):
            guard next.attempts[run]?.phase == .sending else { return ReduceResult(state: next) }
            next.attempts[run]?.error = message
            next.attempts[run]?.outcomeUnknown = isOutcomeUnknown
            return Self.answered(next, run: run, awaitsChange: awaitsChange)
        case .resetForConnectionChange:
            return ReduceResult(state: EvidenceState(layout: next.layout, generation: next.generation + 1))
        }
    }

    private static func answered(
        _ state: EvidenceState, run: String, awaitsChange: Bool
    ) -> ReduceResult<EvidenceState, EvidenceEffect> {
        var next = state
        next.attempts[run]?.phase = awaitsChange ? .confirming(readsLeft: RunActionAttempt.confirmReads) : .finished
        guard next.runId == run else { return ReduceResult(state: next) }
        next.errorMessage = nil
        return fetching(next)
    }

    private static func confirming(
        _ state: EvidenceState, run: String, readsLeft: Int
    ) -> ReduceResult<EvidenceState, EvidenceEffect> {
        var next = state
        guard readsLeft > 0 else {
            next.attempts[run]?.phase = .unconfirmed
            return ReduceResult(state: next)
        }
        next.attempts[run]?.phase = .confirming(readsLeft: readsLeft - 1)
        return fetching(next, delaySeconds: RunActionAttempt.secondsBetweenReads)
    }

    private static func fetching(
        _ state: EvidenceState, delaySeconds: Int = 0
    ) -> ReduceResult<EvidenceState, EvidenceEffect> {
        guard let project = state.card?.projectId ?? state.evidence?.projectId, let run = state.runId else {
            return ReduceResult(state: state)
        }
        var next = state
        next.generation += 1
        next.isLoading = true
        return ReduceResult(state: next, effects: [.fetchEvidence(
            project: project,
            run: run,
            state: state.evidence?.cardState ?? state.card?.cardState ?? .idle,
            title: state.card?.title ?? state.evidence?.title ?? run,
            generation: next.generation,
            delaySeconds: delaySeconds
        )])
    }
}
