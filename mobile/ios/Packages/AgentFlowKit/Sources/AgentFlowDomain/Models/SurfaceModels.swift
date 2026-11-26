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
    public let id: String
    public let title: String
    public let kind: NotificationKind
    public let isError: Bool
    /// Nil when the server sent no time; the UI then omits the age instead of inventing one.
    public let createdAt: Date?
    /// The server's own `kind` when this app does not know it; shown instead of being hidden.
    public let rawKind: String?

    public init(id: String, title: String, kind: NotificationKind, isError: Bool, createdAt: Date?, rawKind: String? = nil) {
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

public struct NotificationsState: Sendable, Equatable {
    public var items: [NotificationItem]
    public var readIds: Set<String>
    public var filter: NotificationFilter
    public var isLoading: Bool
    public var errorMessage: String?

    public init(
        items: [NotificationItem] = [],
        readIds: Set<String> = [],
        filter: NotificationFilter = .all,
        isLoading: Bool = false,
        errorMessage: String? = nil
    ) {
        self.items = items
        self.readIds = readIds
        self.filter = filter
        self.isLoading = isLoading
        self.errorMessage = errorMessage
    }

    public var unreadCount: Int { items.filter { !readIds.contains($0.id) }.count }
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
    case loaded([NotificationItem])
    case loadFailed(String)
    case select(NotificationFilter)
    case markRead(String)
    case markAllRead
}

public enum NotificationsEffect: Sendable, Equatable {
    case restoreReadIds
    case fetchNotifications
    case persistReadIds(Set<String>)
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
            return ReduceResult(state: next, effects: [.restoreReadIds, .fetchNotifications])
        case .readIdsRestored(let ids):
            next.readIds = ids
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
            next.readIds = next.readIds.intersection(Set(items.map(\.id)))
            if !next.visibleFilters.contains(next.filter) { next.filter = .all }
            return ReduceResult(state: next, effects: [.persistReadIds(next.readIds)])
        case .loadFailed(let message):
            next.isLoading = false
            next.errorMessage = message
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
            if !next.visibleFilters.contains(next.filter) { next.filter = .all }
            return ReduceResult(state: next, effects: [.persistReadIds(next.readIds)])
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

    public init(id: String, label: String, status: Status, usedPercent: Int?, resetsAt: Date?) {
        self.id = id
        self.label = label
        self.status = status
        self.usedPercent = usedPercent
        self.resetsAt = resetsAt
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
        budgets: [UsageBudgetRow]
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
    public let occurrenceCount: Int
    public let isPrivate: Bool

    public init(
        id: String,
        contractId: String,
        reasonCode: String,
        status: String,
        ownerRepo: String,
        occurrenceCount: Int,
        isPrivate: Bool
    ) {
        self.id = id
        self.contractId = contractId
        self.reasonCode = reasonCode
        self.status = status
        self.ownerRepo = ownerRepo
        self.occurrenceCount = occurrenceCount
        self.isPrivate = isPrivate
    }

    public var statusLabelKo: String {
        switch status {
        case "linked_issue", "issue_linked": return "이슈 연결"
        case "reported": return "신고"
        case "fix_pr", "fix_pr_open": return "수정 PR"
        case "awaiting_rollout", "awaiting_deploy": return "배포 확인 대기"
        case "draft": return "초안"
        default: return status
        }
    }
}

public struct IncidentOverview: Sendable, Equatable {
    public let sharedDrafts: [IncidentDraftRow]
    public let privateDrafts: [IncidentDraftRow]
    public let unobservedCount: Int
    public let envOnlyCount: Int

    public init(
        sharedDrafts: [IncidentDraftRow],
        privateDrafts: [IncidentDraftRow],
        unobservedCount: Int,
        envOnlyCount: Int
    ) {
        self.sharedDrafts = sharedDrafts
        self.privateDrafts = privateDrafts
        self.unobservedCount = unobservedCount
        self.envOnlyCount = envOnlyCount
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
        case .loadFailed(let message):
            next.isLoading = false
            next.errorMessage = message
            return ReduceResult(state: next)
        }
    }
}

// MARK: - Threads (스레드): rooms

public struct RoomSummary: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let name: String
    public let mode: String
    public let state: String
    public let memberCount: Int
    public let maxHops: Int

    public init(id: String, name: String, mode: String, state: String, memberCount: Int, maxHops: Int) {
        self.id = id
        self.name = name
        self.mode = mode
        self.state = state
        self.memberCount = memberCount
        self.maxHops = maxHops
    }

    public var metaLine: String {
        "구성원 \(memberCount)명 · \(UserFacingCopy.roomStateLabelKo(state))"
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

    public init(id: String, label: String, lastSeenAt: Date?, isCurrent: Bool, scope: String? = nil, biometricKeyRegistered: Bool? = nil) {
        self.biometricKeyRegistered = biometricKeyRegistered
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
        case .standard?: return "승인·검토 (\(scope))"
        case .readonly?: return "보기만 (\(scope))"
        case nil: return scope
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

public struct RunAction: Identifiable, Sendable, Equatable, Hashable {
    public let index: Int
    public let op: String
    public let label: String
    public let actionKey: String

    public var id: Int { index }

    public init(index: Int, op: String, label: String, actionKey: String) {
        self.index = index
        self.op = op
        self.label = label
        self.actionKey = actionKey
    }
}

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

    public init(
        runId: String,
        projectId: String,
        title: String,
        cardState: CardState,
        diffFiles: [DiffFile],
        visualItems: [VisualEvidenceItem],
        pullRequest: RunPullRequest?,
        actions: [RunAction]
    ) {
        self.runId = runId
        self.projectId = projectId
        self.title = title
        self.cardState = cardState
        self.diffFiles = diffFiles
        self.visualItems = visualItems
        self.pullRequest = pullRequest
        self.actions = actions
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
}

public struct EvidenceState: Sendable, Equatable {
    public var card: BoardCard?
    public var evidence: RunEvidence?
    public var layout: DiffLayout
    public var isLoading: Bool
    public var errorMessage: String?
    public var pendingActionIndex: Int?
    public var lastResult: ActionResult?

    public init(
        card: BoardCard? = nil,
        evidence: RunEvidence? = nil,
        layout: DiffLayout = .unified,
        isLoading: Bool = false,
        errorMessage: String? = nil,
        pendingActionIndex: Int? = nil,
        lastResult: ActionResult? = nil
    ) {
        self.card = card
        self.evidence = evidence
        self.layout = layout
        self.isLoading = isLoading
        self.errorMessage = errorMessage
        self.pendingActionIndex = pendingActionIndex
        self.lastResult = lastResult
    }
}

public enum EvidenceIntent: Sendable, Equatable {
    case open(BoardCard)
    case loaded(RunEvidence)
    case loadFailed(String)
    case setLayout(DiffLayout)
    case perform(RunAction)
    case performed(ActionResult)
    case performFailed(String)
}

public enum EvidenceEffect: Sendable, Equatable {
    case fetchEvidence(project: String, run: String, state: CardState, title: String)
    case runAction(project: String, run: String, action: RunAction)
}

public struct EvidenceReducer: MviReducer {
    public init() {}

    public func reduce(state: EvidenceState, intent: EvidenceIntent) -> ReduceResult<EvidenceState, EvidenceEffect> {
        var next = state
        switch intent {
        case .open(let card):
            guard case .afRun(let project, let run) = card.origin else { return ReduceResult(state: next) }
            next = EvidenceState(card: card, layout: state.layout, isLoading: true)
            return ReduceResult(
                state: next,
                effects: [.fetchEvidence(project: project, run: run, state: card.cardState, title: card.title)]
            )
        case .loaded(let evidence):
            next.isLoading = false
            next.evidence = evidence
            return ReduceResult(state: next)
        case .loadFailed(let message):
            next.isLoading = false
            next.errorMessage = message
            return ReduceResult(state: next)
        case .setLayout(let layout):
            next.layout = layout
            return ReduceResult(state: next)
        case .perform(let action):
            guard next.pendingActionIndex == nil, let evidence = next.evidence else {
                return ReduceResult(state: next)
            }
            next.pendingActionIndex = action.index
            next.lastResult = nil
            next.errorMessage = nil
            return ReduceResult(
                state: next,
                effects: [.runAction(project: evidence.projectId, run: evidence.runId, action: action)]
            )
        case .performed(let result):
            next.pendingActionIndex = nil
            next.lastResult = result
            return ReduceResult(state: next)
        case .performFailed(let message):
            next.pendingActionIndex = nil
            next.errorMessage = message
            return ReduceResult(state: next)
        }
    }
}
