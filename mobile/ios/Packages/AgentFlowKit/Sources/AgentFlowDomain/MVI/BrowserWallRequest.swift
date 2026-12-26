public struct BrowserWallRequest: Sendable, Equatable {
    public enum Phase: Sendable, Equatable {
        case sending
        case accepted
        case failed(String)
    }

    public let action: String
    public let runId: String?
    public let phase: Phase

    public init(action: String, runId: String?, phase: Phase) {
        self.action = action
        self.runId = runId
        self.phase = phase
    }

    public var blocksAnswer: Bool { failureMessage == nil }

    public var failureMessage: String? {
        if case .failed(let message) = phase { return message }
        return nil
    }

    func moved(to phase: Phase) -> BrowserWallRequest {
        BrowserWallRequest(action: action, runId: runId, phase: phase)
    }
}

extension BotsState {
    func startsWallRequest(botId: String, runId: String?) -> Bool {
        guard let current = browserWallRequestByBotId[botId], current.runId == runId else { return true }
        return !current.blocksAnswer
    }

    mutating func moveWallRequest(botId: String, runId: String?, to phase: BrowserWallRequest.Phase) {
        guard let current = browserWallRequestByBotId[botId], current.runId == runId else { return }
        browserWallRequestByBotId[botId] = current.moved(to: phase)
    }
}
