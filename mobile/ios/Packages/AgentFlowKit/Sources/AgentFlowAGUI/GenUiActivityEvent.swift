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

enum GenUiOwner: Sendable, Equatable, Hashable {
    case missing
    case valid(String)
    case unreadable
    case conflict

    var botId: String? {
        if case .valid(let id) = self { return id }
        return nil
    }

    static func resolve(outer: GenUiOwner, content: [String?]) -> GenUiOwner {
        switch outer {
        case .conflict:
            return .conflict
        case .unreadable:
            return .unreadable
        case .valid(let outerId):
            let distinct = Set(content.compactMap { $0 })
            if distinct.contains(where: { $0 != outerId }) { return .conflict }
            if !distinct.isEmpty && content.contains(where: { $0 == nil }) { return .unreadable }
            return .valid(outerId)
        case .missing:
            let distinct = Set(content.compactMap { $0 })
            if distinct.count > 1 { return .conflict }
            if content.contains(where: { $0 == nil }) { return .unreadable }
            return distinct.first.map(GenUiOwner.valid) ?? .missing
        }
    }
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
    let owner: GenUiOwner
    let change: Change
    let timestamp: Int64

    init(
        messageId: String,
        activityType: String = GenUiActivityMapper.activityType,
        owner: GenUiOwner = .missing,
        change: Change,
        timestamp: Int64 = 0
    ) {
        self.messageId = messageId
        self.activityType = activityType
        switch change {
        case .snapshot(let content, _):
            let contentOwners: [String?] = content["botId"] == nil ? [] : [GenUiActivityMapper.exactBotId(content["botId"])]
            self.owner = GenUiOwner.resolve(outer: owner, content: contentOwners)
        case .patch, .rejectedSnapshot, .rejectedUpdate:
            self.owner = owner
        }
        self.change = change.normalized
        self.timestamp = timestamp
    }

    var claimedBotId: String? { owner.botId }

    func isAddressed(to boundBotId: String?) -> Bool {
        switch owner {
        case .conflict:
            return false
        case .unreadable:
            return boundBotId == nil
        case .missing:
            return true
        case .valid(let id):
            return boundBotId == nil || boundBotId == id
        }
    }

    var hasConflictingBotIds: Bool { owner == .conflict }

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
        let isUnreadableOwner = owner == .unreadable
        switch change {
        case .snapshot(let content, let replace): return snapshot(content, replace)
        case .patch(let patch): return delta(patch)
        case .rejectedSnapshot:
            return snapshot(isUnreadableOwner ? hiddenOwnerContent : GenUiActivityMapper.rejectedContent, true)
        case .rejectedUpdate:
            return isUnreadableOwner ? snapshot(hiddenOwnerContent, false) : delta([.remove(path: "")])
        }
    }
}
