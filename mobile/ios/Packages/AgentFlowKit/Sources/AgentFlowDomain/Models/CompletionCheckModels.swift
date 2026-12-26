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

package enum CompletionCheckUsageFailure {
    package static func words(_ error: Error) -> String {
        let unread = "사용량을 불러오지 못했어요."
        guard case DomainError.serverRefused(let code, let message) = error else { return unread }
        switch code.lowercased() {
        case "mobile_readonly", "mobile_scope_denied", "mobile_forbidden", "readonly_forbidden", "readonly_scope":
            return "보기만 권한으로 연결된 기기에서는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요."
        case "project_forbidden":
            return "이 프로젝트에 접근할 권한이 없습니다."
        case "forbidden":
            return "이 기기의 권한으로는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요."
        default:
            let sentence = message.trimmingCharacters(in: .whitespacesAndNewlines)
            if sentence.isEmpty || sentence.hasPrefix("Server returned status") { return unread }
            let korean = #"^[^A-Za-z]*[가-힣]|[가-힣](니다|세요|시오|아요|어요|해요|예요|에요)"#
            if sentence.range(of: korean, options: .regularExpression) != nil { return sentence }
            switch code.lowercased() {
            case "session_not_found": return "대화를 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요."
            case "not_found": return "대상을 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요."
            default: break
            }
            if code.isEmpty || code.hasPrefix("http_") { return unread }
            let known = UserFacingCopy.refusalMessageKo(code: code, fallback: "")
            let unknown = UserFacingCopy.refusalMessageKo(code: "", fallback: "")
            return known.isEmpty || known == unknown ? "처리하지 못했습니다 (\(code))" : known
        }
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
    package var usageFailure: String?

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
    package func withUsage(
        _ usage: CompletionCheckUsage?, isLoading: Bool = false, failure: String? = nil
    ) -> [CompletionCheck] {
        let owners = indices.filter { !self[$0].autoTurnIds.isEmpty }
        guard owners.count == 1, let owner = owners.first else { return self }
        let turns = Set(self[owner].autoTurnIds).count
        let own = usage.flatMap { $0.turns == turns ? $0 : nil }
        var next = self
        next[owner].usage = own
        next[owner].isUsageLoading = isLoading && own?.totalTokens == nil
        next[owner].usageFailure = isLoading ? nil : failure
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
