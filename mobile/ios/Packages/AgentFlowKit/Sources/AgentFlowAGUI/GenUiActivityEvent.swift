import Foundation

enum GenUiEnvelope: Equatable {
    case ordinary
    case untrusted
    case dispatch(GenUiActivityEvent)
}

enum GenUiEnvelopeError: Error, Equatable {
    case untrustedIdentity
    case unverifiedEnvelope
}

public struct GenUiActivityEvent: Sendable, Hashable {
    enum Change: Sendable, Hashable {
        case snapshot(content: [String: JsonValue], replace: Bool)
        case patch([JsonPatchOp])
        case rejectedSnapshot
        case rejectedUpdate

        var normalized: Change {
            if self == .snapshot(content: GenUiActivityMapper.rejectedContent, replace: true) { return .rejectedSnapshot }
            return self == .patch([.remove(path: "")]) ? .rejectedUpdate : self
        }
    }

    let messageId: String
    let activityType: String
    let botId: String?
    let change: Change
    let timestamp: Int64

    init(
        messageId: String,
        activityType: String = GenUiActivityMapper.activityType,
        botId: String? = nil,
        change: Change,
        timestamp: Int64 = 0
    ) {
        self.messageId = messageId
        self.activityType = activityType
        self.botId = botId
        self.change = change.normalized
        self.timestamp = timestamp
    }

    var contentBotId: String? {
        guard case .snapshot(let content, _) = change else { return nil }
        return GenUiActivityMapper.exactBotId(content["botId"])
    }

    var claimedBotId: String? { botId ?? contentBotId }

    var hasConflictingBotIds: Bool {
        guard let botId, let contentBotId else { return false }
        return botId != contentBotId
    }

    var createsActivity: Bool {
        switch change {
        case .snapshot(_, let replace): return replace
        case .rejectedSnapshot: return true
        case .patch, .rejectedUpdate: return false
        }
    }

    var wireEvent: AgUiEvent {
        func snapshot(_ content: [String: JsonValue], _ replace: Bool) -> AgUiEvent {
            .activitySnapshot(
                messageId: messageId, activityType: activityType, content: content, replace: replace, timestamp: timestamp
            )
        }
        func delta(_ patch: [JsonPatchOp]) -> AgUiEvent {
            .activityDelta(messageId: messageId, activityType: activityType, patch: patch, timestamp: timestamp)
        }
        switch change {
        case .snapshot(let content, let replace): return snapshot(content, replace)
        case .patch(let patch): return delta(patch)
        case .rejectedSnapshot: return snapshot(GenUiActivityMapper.rejectedContent, true)
        case .rejectedUpdate: return delta([.remove(path: "")])
        }
    }
}
