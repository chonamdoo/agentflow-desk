import Foundation

/// Why a card is waiting. Same vocabulary, glyphs and labels as the desktop board.
public enum WaitingKind: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case human
    case providerBackoff = "provider_backoff"
    case ci
    case controller
    case none

    public init(serverValue: String?) {
        self = serverValue.flatMap(WaitingKind.init(rawValue:)) ?? .none
    }

    public var labelKo: String {
        switch self {
        case .human: return "사람"
        case .providerBackoff: return "프로바이더 한도"
        case .ci: return "CI"
        case .controller: return "컨트롤러"
        case .none: return "없음"
        }
    }

    /// Short label used by the board filter chips.
    public var filterLabelKo: String {
        self == .providerBackoff ? "프로바이더" : labelKo
    }

    public var tone: StatusTone {
        switch self {
        case .human: return .needs
        case .providerBackoff, .ci: return .running
        case .controller: return .refusal
        case .none: return .idle
        }
    }

    /// Kinds offered as board filter chips, in design order.
    public static let filterOrder: [WaitingKind] = [.human, .providerBackoff, .ci, .controller]
}

public struct BoardCard: Identifiable, Sendable, Equatable, Hashable {
    public enum Origin: Sendable, Equatable, Hashable {
        case afRun(project: String, run: String)
        case approval(approvalId: String)
    }

    public let id: String
    public let title: String
    public let cardState: CardState
    /// The server's raw `card_state` when it is not one this app knows.
    public let rawState: String?
    public let waitingKind: WaitingKind
    public let kindTag: String?
    public let origin: Origin
    public let characterSeed: String
    public let projectName: String?
    public let waitingSince: Date?
    public let retryAt: Date?
    public let retries: Int?
    public let expiresAt: Date?
    public let requiresBiometric: Bool
    public let summary: ApprovalSummary?
    public let securityWarning: String?

    public init(
        id: String,
        title: String,
        cardState: CardState,
        rawState: String? = nil,
        waitingKind: WaitingKind,
        kindTag: String? = nil,
        origin: Origin,
        characterSeed: String,
        projectName: String? = nil,
        waitingSince: Date? = nil,
        retryAt: Date? = nil,
        retries: Int? = nil,
        expiresAt: Date? = nil,
        requiresBiometric: Bool = false,
        summary: ApprovalSummary? = nil,
        securityWarning: String? = nil
    ) {
        self.id = id
        self.title = title
        self.cardState = cardState
        self.rawState = rawState
        self.waitingKind = waitingKind
        self.kindTag = kindTag
        self.origin = origin
        self.characterSeed = characterSeed
        self.projectName = projectName
        self.waitingSince = waitingSince
        self.retryAt = retryAt
        self.retries = retries
        self.expiresAt = expiresAt
        self.requiresBiometric = requiresBiometric
        self.summary = summary
        let trimmedWarning = securityWarning?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.securityWarning = (trimmedWarning?.isEmpty == false) ? trimmedWarning : nil
    }

    public var botCharacterState: BotCharacterState {
        switch cardState {
        case .working: return .working
        case .needsYou: return .needsYou
        case .blocked: return .blocked
        case .paused: return .paused
        case .readyToMerge: return .readyToMerge
        case .cancelled: return .cancelled
        case .queued, .prOpen, .merged, .aborting, .idle: return .idle
        }
    }

    public var runId: String? {
        if case .afRun(_, let run) = origin { return run }
        return nil
    }

    public var projectId: String? {
        if case .afRun(let project, _) = origin { return project }
        return nil
    }

    public var localizedKindLabelKo: String? {
        UserFacingCopy.boardKindLabelKo(kindTag)
    }

    public var primaryCategoryLabelKo: String {
        if let actionClass = summary?.actionClass {
            return actionClass.localizedLabelKo
        }
        if case .approval = origin {
            return "확인 요청"
        }
        return "코딩 작업"
    }

    public func metaLine(now: Date, timeZone: TimeZone = .current) -> String {
        var parts: [String] = []
        if let projectName, !projectName.isEmpty {
            parts.append(projectName)
        }
        if let expiresAt {
            let minutes = max(0, Int((expiresAt.timeIntervalSince(now) / 60).rounded(.up)))
            parts.append("\(minutes)분 남음")
        }
        if requiresBiometric {
            parts.append("Face ID 필요")
        }
        if waitingKind == .providerBackoff, let retryAt {
            var retry = "\(Self.clock(retryAt, timeZone: timeZone)) 재시도"
            if let retries { retry += " · \(retries)회" }
            parts.append(retry)
        } else if let waitingSince {
            let minutes = max(0, Int(now.timeIntervalSince(waitingSince) / 60))
            parts.append("\(minutes)분 대기")
        }
        return parts.joined(separator: " · ")
    }

    public static func clock(_ date: Date, timeZone: TimeZone = .current) -> String {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let parts = calendar.dateComponents([.hour, .minute], from: date)
        return String(format: "%02d:%02d", parts.hour ?? 0, parts.minute ?? 0)
    }

    fileprivate var attentionRank: Int {
        switch cardState {
        case .needsYou: return 0
        case .readyToMerge: return 1
        case .blocked: return 2
        case .prOpen: return 3
        case .aborting: return 4
        default: return 5
        }
    }
}

public struct RunPullRequest: Sendable, Equatable, Hashable {
    public let run: String
    public let sha: String
    public let url: String
    public let merged: Bool

    public init(run: String, sha: String, url: String, merged: Bool) {
        self.run = run
        self.sha = sha
        self.url = url
        self.merged = merged
    }
}

/// One authoritative read of the board: runs from `af` plus pending bot approvals.
public struct BoardSnapshot: Sendable, Equatable {
    public let cards: [BoardCard]
    public let pullRequests: [RunPullRequest]
    public let holdActive: Bool
    public let toolApprovalsWarning: String?

    public init(
        cards: [BoardCard],
        pullRequests: [RunPullRequest] = [],
        holdActive: Bool = false,
        toolApprovalsWarning: String? = nil
    ) {
        self.cards = cards
        self.pullRequests = pullRequests
        self.holdActive = holdActive
        self.toolApprovalsWarning = toolApprovalsWarning
    }
}

public enum BoardFilter: Sendable, Equatable, Hashable {
    case all
    case kind(WaitingKind)
}

public struct BoardState: Sendable, Equatable {
    public var cards: [BoardCard]
    public var pullRequests: [RunPullRequest]
    public var filter: BoardFilter
    public var isLoading: Bool
    public var hasLoaded: Bool
    public var errorMessage: String?
    public var toolApprovalsWarning: String?
    public fileprivate(set) var loadGeneration = 0
    public fileprivate(set) var reloadPending = false

    public init(
        cards: [BoardCard] = [],
        pullRequests: [RunPullRequest] = [],
        filter: BoardFilter = .all,
        isLoading: Bool = false,
        hasLoaded: Bool = false,
        errorMessage: String? = nil,
        toolApprovalsWarning: String? = nil
    ) {
        self.cards = cards
        self.pullRequests = pullRequests
        self.filter = filter
        self.isLoading = isLoading
        self.hasLoaded = hasLoaded
        self.errorMessage = errorMessage
        self.toolApprovalsWarning = toolApprovalsWarning
    }

    /// Cards that need a person or are in play. Provider backoff is progress, not failure, so it
    /// is listed separately and never counted in the title.
    public var attentionCards: [BoardCard] {
        cards.filter { $0.waitingKind != .providerBackoff }
    }

    public var notFailureCards: [BoardCard] {
        cards.filter { $0.waitingKind == .providerBackoff }
    }

    public var titleCount: Int { attentionCards.count }

    public var visibleAttention: [BoardCard] {
        switch filter {
        case .all: return attentionCards
        case .kind(let kind): return attentionCards.filter { $0.waitingKind == kind }
        }
    }

    public var visibleNotFailure: [BoardCard] {
        switch filter {
        case .all, .kind(.providerBackoff): return notFailureCards
        case .kind: return []
        }
    }

    public func count(for filter: BoardFilter) -> Int {
        switch filter {
        case .all: return attentionCards.count
        case .kind(let kind): return cards.filter { $0.waitingKind == kind }.count
        }
    }

    /// 전체 is always shown; a kind chip disappears when it would show zero.
    public var visibleFilters: [BoardFilter] {
        [.all] + WaitingKind.filterOrder.compactMap { kind in
            count(for: .kind(kind)) > 0 ? .kind(kind) : nil
        }
    }

    public static func ordered(_ cards: [BoardCard]) -> [BoardCard] {
        cards.enumerated().sorted { lhs, rhs in
            if lhs.element.attentionRank != rhs.element.attentionRank {
                return lhs.element.attentionRank < rhs.element.attentionRank
            }
            return lhs.offset < rhs.offset
        }.map(\.element)
    }
}

public enum BoardIntent: Sendable, Equatable {
    case load
    case loaded(BoardSnapshot, generation: Int? = nil)
    case loadFailed(String, generation: Int? = nil)
    case loadDiscarded(generation: Int)
    case approvalAccessLost(String?)
    case resetForConnectionChange
    case select(BoardFilter)
}

extension BoardState {
    fileprivate mutating func followUpFetch() -> BoardEffect? {
        guard reloadPending else { return nil }
        reloadPending = false
        loadGeneration += 1
        return .fetchBoard(generation: loadGeneration)
    }
}

public enum BoardEffect: Sendable, Equatable {
    case fetchBoard(generation: Int)
}

public struct BoardReducer: MviReducer {
    public init() {}

    public func reduce(state: BoardState, intent: BoardIntent) -> ReduceResult<BoardState, BoardEffect> {
        var next = state
        switch intent {
        case .load:
            guard !next.isLoading else {
                next.reloadPending = true
                return ReduceResult(state: next)
            }
            next.isLoading = true
            next.errorMessage = nil
            next.loadGeneration += 1
            return ReduceResult(state: next, effects: [.fetchBoard(generation: next.loadGeneration)])
        case .loaded(let snapshot, let generation):
            guard generation.map({ $0 == next.loadGeneration }) ?? true else { return ReduceResult(state: next) }
            let followUp = next.followUpFetch()
            next.isLoading = followUp != nil
            next.hasLoaded = true
            next.errorMessage = nil
            next.toolApprovalsWarning = snapshot.toolApprovalsWarning
            next.cards = BoardState.ordered(snapshot.cards)
            next.pullRequests = snapshot.pullRequests
            if !next.visibleFilters.contains(next.filter) {
                next.filter = .all
            }
            return ReduceResult(state: next, effects: followUp.map { [$0] } ?? [])
        case .loadFailed(let message, let generation):
            guard generation.map({ $0 == next.loadGeneration }) ?? true else { return ReduceResult(state: next) }
            let followUp = next.followUpFetch()
            next.isLoading = followUp != nil
            next.hasLoaded = true
            next.errorMessage = message
            return ReduceResult(state: next, effects: followUp.map { [$0] } ?? [])
        case .loadDiscarded(let generation):
            guard generation == next.loadGeneration else { return ReduceResult(state: next) }
            let followUp = next.followUpFetch()
            next.isLoading = followUp != nil
            return ReduceResult(state: next, effects: followUp.map { [$0] } ?? [])
        case .approvalAccessLost(let message):
            next.loadGeneration += 1
            next.reloadPending = false
            next.isLoading = false
            next.hasLoaded = true
            next.cards = next.cards.filter {
                if case .approval = $0.origin { return false }
                return true
            }
            if !next.visibleFilters.contains(next.filter) {
                next.filter = .all
            }
            next.errorMessage = message
            next.toolApprovalsWarning = nil
            return ReduceResult(state: next)
        case .resetForConnectionChange:
            next = BoardState()
            next.loadGeneration = state.loadGeneration + 1
            return ReduceResult(state: next)
        case .select(let filter):
            next.filter = filter
            return ReduceResult(state: next)
        }
    }
}
