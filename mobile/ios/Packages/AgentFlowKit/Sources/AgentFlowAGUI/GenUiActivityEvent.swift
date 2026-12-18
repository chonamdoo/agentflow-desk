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

        var namesUnreadableBotId: Bool {
            guard case .snapshot(let content, _) = self else { return false }
            return !GenUiActivityMapper.isValidBotId(content["botId"])
        }

        var normalized: Change {
            switch self {
            case .snapshot(let content, let replace):
                let hidesOwner = namesUnreadableBotId
                let body = hidesOwner ? content.filter { $0.key != "botId" } : content
                guard body == GenUiActivityMapper.rejectedContent, replace || hidesOwner else { return self }
                return replace ? .rejectedSnapshot : .rejectedUpdate
            case .patch(let operations):
                return operations == [.remove(path: "")] ? .rejectedUpdate : self
            case .rejectedSnapshot, .rejectedUpdate:
                return self
            }
        }
    }

    let messageId: String
    let activityType: String
    let botId: String?
    let hidesOwner: Bool
    let change: Change
    let timestamp: Int64

    init(
        messageId: String,
        activityType: String = GenUiActivityMapper.activityType,
        botId: String? = nil,
        hidesOwner: Bool = false,
        change: Change,
        timestamp: Int64 = 0
    ) {
        self.messageId = messageId
        self.activityType = activityType
        self.botId = botId
        switch change {
        case .snapshot: self.hidesOwner = botId == nil && change.namesUnreadableBotId
        case .patch: self.hidesOwner = false
        case .rejectedSnapshot, .rejectedUpdate: self.hidesOwner = hidesOwner
        }
        self.change = change.normalized
        self.timestamp = timestamp
    }

    var contentBotId: String? {
        guard case .snapshot(let content, _) = change else { return nil }
        return GenUiActivityMapper.exactBotId(content["botId"])
    }

    var claimedBotId: String? { botId ?? contentBotId }

    func isAddressed(to owner: String?) -> Bool {
        guard !hasConflictingBotIds else { return false }
        guard let owner else { return true }
        return !hidesOwner && (claimedBotId == nil || claimedBotId == owner)
    }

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
        var hiddenOwnerContent = GenUiActivityMapper.rejectedContent
        hiddenOwnerContent["botId"] = .null
        switch change {
        case .snapshot(let content, let replace): return snapshot(content, replace)
        case .patch(let patch): return delta(patch)
        case .rejectedSnapshot:
            return snapshot(hidesOwner ? hiddenOwnerContent : GenUiActivityMapper.rejectedContent, true)
        case .rejectedUpdate:
            return hidesOwner ? snapshot(hiddenOwnerContent, false) : delta([.remove(path: "")])
        }
    }
}
