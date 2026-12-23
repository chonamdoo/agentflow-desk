import Foundation

public struct CompletionCheckFailure: Codable, Sendable, Equatable, Hashable {
    public let command: String
    public let exitCode: Int?
    public let timedOut: Bool

    public init(command: String, exitCode: Int? = nil, timedOut: Bool = false) {
        self.command = command
        self.exitCode = exitCode
        self.timedOut = timedOut
    }
}

public struct CompletionCheckUsage: Codable, Sendable, Equatable, Hashable {
    public let turns: Int
    public let unknownTurns: Int
    public let totalTokens: Int?
    public let costUsd: Double?

    public init(turns: Int, unknownTurns: Int = 0, totalTokens: Int? = nil, costUsd: Double? = nil) {
        self.turns = turns
        self.unknownTurns = unknownTurns
        self.totalTokens = totalTokens
        self.costUsd = costUsd
    }
}

public struct CompletionCheck: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let state: String?
    public let status: String?
    public let reason: String?
    public let stoppedBy: String?
    public let stopDetail: String?
    public let returnedCount: Int?
    public let maxReturns: Int?
    public let failures: [CompletionCheckFailure]
    public let autoTurnIds: [String]
    public let afterMessageId: String?
    package var usage: CompletionCheckUsage?
    package var isUsageLoading = false

    public init(
        id: String,
        state: String? = nil,
        status: String? = nil,
        reason: String? = nil,
        stoppedBy: String? = nil,
        stopDetail: String? = nil,
        returnedCount: Int? = nil,
        maxReturns: Int? = nil,
        failures: [CompletionCheckFailure] = [],
        autoTurnIds: [String] = [],
        afterMessageId: String? = nil
    ) {
        self.id = id
        self.state = state
        self.status = status
        self.reason = reason
        self.stoppedBy = stoppedBy
        self.stopDetail = stopDetail
        self.returnedCount = returnedCount
        self.maxReturns = maxReturns
        self.failures = failures
        self.autoTurnIds = autoTurnIds
        self.afterMessageId = afterMessageId
    }
}

extension [CompletionCheck] {
    package func withUsage(_ usage: CompletionCheckUsage?, isLoading: Bool = false) -> [CompletionCheck] {
        let owners = indices.filter { !self[$0].autoTurnIds.isEmpty }
        guard owners.count == 1, let owner = owners.first else { return self }
        let turns = Set(self[owner].autoTurnIds).count
        let own = usage.flatMap { $0.turns == turns ? $0 : nil }
        var next = self
        next[owner].usage = own
        next[owner].isUsageLoading = isLoading && own?.totalTokens == nil
        return next
    }
}

public struct AutomaticReturn: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let number: Int?
    public let afterMessageId: String?

    public init(id: String, number: Int? = nil, afterMessageId: String? = nil) {
        self.id = id
        self.number = number
        self.afterMessageId = afterMessageId
    }

    public var words: String {
        "검사 결과를 봇에게 저절로 돌려줬어요" + (number.map { " · \($0)번째" } ?? "")
    }
}

public enum CompletionCheckEntry: Identifiable, Sendable, Equatable {
    case check(CompletionCheck)
    case sent(AutomaticReturn)

    public var id: String {
        switch self {
        case .check(let check): return "check-\(check.id)"
        case .sent(let sent): return "sent-\(sent.id)"
        }
    }

    fileprivate var afterMessageId: String? {
        switch self {
        case .check(let check): return check.afterMessageId
        case .sent(let sent): return sent.afterMessageId
        }
    }
}

public struct CompletionCheckPlacement: Sendable, Equatable {
    public let leading: [CompletionCheckEntry]
    public let trailing: [CompletionCheckEntry]
    private let byMessage: [String: [CompletionCheckEntry]]

    public init(checks: [CompletionCheck], returns: [AutomaticReturn], messageIds: [String], isOpen: Bool) {
        let known = Set(messageIds)
        var leading: [CompletionCheckEntry] = []
        var trailing: [CompletionCheckEntry] = []
        var byMessage: [String: [CompletionCheckEntry]] = [:]
        let shown = isOpen ? checks.map(CompletionCheckEntry.check) + returns.map(CompletionCheckEntry.sent) : []
        for entry in shown {
            guard let anchor = entry.afterMessageId else {
                leading.append(entry)
                continue
            }
            if known.contains(anchor) {
                byMessage[anchor, default: []].append(entry)
            } else {
                trailing.append(entry)
            }
        }
        self.leading = leading
        self.trailing = trailing
        self.byMessage = byMessage
    }

    public func after(_ messageId: String) -> [CompletionCheckEntry] {
        byMessage[messageId] ?? []
    }
}
