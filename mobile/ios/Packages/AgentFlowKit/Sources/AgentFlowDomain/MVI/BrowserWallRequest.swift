public struct BrowserWallRequest: Sendable, Equatable {
    public enum Phase: Sendable, Equatable {
        case sending
        case accepted
        case failed(String)
    }

    public let action: String
    public let runId: String?
    public let wallAt: String
    public let phase: Phase

    public init(action: String, runId: String?, wallAt: String = "", phase: Phase) {
        self.action = action
        self.runId = runId
        self.wallAt = wallAt
        self.phase = phase
    }

    public var blocksAnswer: Bool { failureMessage == nil }

    public func answers(runId: String?, wallAt: String) -> Bool {
        self.runId == runId && self.wallAt == wallAt
    }

    public var failureMessage: String? {
        if case .failed(let message) = phase { return message }
        return nil
    }

    func moved(to phase: Phase) -> BrowserWallRequest {
        BrowserWallRequest(action: action, runId: runId, wallAt: wallAt, phase: phase)
    }
}

extension BotsState {
    func startsWallRequest(botId: String, runId: String?, wallAt: String) -> Bool {
        guard let current = browserWallRequestByBotId[botId], current.answers(runId: runId, wallAt: wallAt) else {
            return true
        }
        return !current.blocksAnswer
    }

    mutating func moveWallRequest(botId: String, runId: String?, wallAt: String, to phase: BrowserWallRequest.Phase) {
        guard let current = browserWallRequestByBotId[botId], current.answers(runId: runId, wallAt: wallAt) else {
            return
        }
        browserWallRequestByBotId[botId] = current.moved(to: phase)
    }
}
