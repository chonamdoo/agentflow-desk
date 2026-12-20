import AgentFlowDomain
import Foundation

public protocol GenUiCardClient: Sendable {
    func fetchGenUiCards(host: RemoteHostProfile, botId: String) async throws -> GenUiCardList
}

public struct GenUiCardList: Sendable, Equatable {
    struct Card: Sendable, Equatable {
        let blockId: String
        let content: [String: JsonValue]
        let block: GenUiBlock?

        var isOpen: Bool {
            content["status"] == .string("open")
                && ["approvalId", "submittedValues"].allSatisfy { (content[$0] ?? .null) == .null }
        }
    }

    let botId: String
    private(set) var cards: [Card]

    public init?(data: Data, botId: String) {
        guard let text = String(data: data, encoding: .utf8),
              let entries = (try? A2UiLosslessJson.parse(text))?.objectValue?["blocks"]?.arrayValue else { return nil }
        var blockIds: Set<String> = []
        var cards: [Card] = []
        for entry in entries {
            guard let content = entry.objectValue,
                  let owner = content["botId"]?.stringValue, owner.utf8.elementsEqual(botId.utf8),
                  let blockId = A2UiIdentity(content["blockId"]).value, content["blockId"] == .string(blockId),
                  blockIds.insert(blockId).inserted,
                  let card = Self.card(blockId: blockId, content: content) else { return nil }
            cards.append(card)
        }
        self.botId = botId
        self.cards = cards
    }

    private static func card(blockId: String, content: [String: JsonValue]) -> Card? {
        let messageId = GenUiActivityMapper.messageIdPrefix + blockId
        guard GenUiActivityMapper.verifiedBlockId(of: content, messageId: messageId) == blockId,
              GenUiActivityMapper.rejectedSurfaceContent(of: content, blockId: blockId) == nil else { return nil }
        let conversation = content["conversationId"] ?? .null
        guard conversation == .null || conversation.stringValue != nil else { return nil }
        let item = AgUiActivityItem(
            id: messageId, activityType: GenUiActivityMapper.activityType, content: content, timestamp: 0
        )
        let block = GenUiActivityMapper.block(from: item, agentName: "")
        let card = Card(blockId: blockId, content: content, block: block)
        guard card.isOpen else { return card }
        guard let block, case .allowed = GenUiGateEvaluator.evaluate(block),
              GenUiActivityMapper.hasReadableFields(content, blockId: blockId) else { return nil }
        return card
    }

    public func activities(for botId: String, conversationId: String?) -> [AgUiActivityItem] {
        guard self.botId.utf8.elementsEqual(botId.utf8) else { return [] }
        return cards.compactMap { card in
            let messageId = GenUiActivityMapper.messageIdPrefix + card.blockId
            guard card.isOpen || card.content["status"] == .string("submitted") else { return nil }
            if let conversationId {
                guard !conversationId.isEmpty, let owner = card.content["conversationId"]?.stringValue,
                      owner.utf8.elementsEqual(conversationId.utf8) else { return nil }
            } else if (card.content["conversationId"] ?? .null) != .null {
                return nil
            }
            let event = GenUiActivityEvent(
                messageId: messageId, activityType: GenUiActivityMapper.activityType, owner: .valid(botId),
                change: .snapshot(content: card.content, replace: true), timestamp: 0
            )
            var item = AgUiActivityItem(opening: event)
            guard item.applyGenUi(event) else { return nil }
            return item
        }
    }

    func filter(_ isIncluded: (Card) -> Bool) -> GenUiCardList {
        var list = self
        list.cards = cards.filter(isIncluded)
        return list
    }
}

extension AgUiStateReducer {
    public static func replaceCards(with list: GenUiCardList, in state: AgUiSessionState) -> AgUiSessionState {
        list.cards.reduce(state) { current, card in
            let shown = current.activities.filter {
                $0.submissionBlockId == card.blockId && ($0.boundBotId == nil || $0.boundBotId == list.botId)
            }
            return shown.reduce(current) { next, activity in
                let event = GenUiActivityEvent(
                    messageId: activity.id, activityType: activity.activityType, owner: .valid(list.botId),
                    change: .snapshot(content: card.content, replace: true), timestamp: activity.timestamp
                )
                return apply(.genUiActivity(event), to: next)
            }
        }
    }
}
