import AgentFlowDomain
import Foundation

public protocol GenUiCardClient: Sendable {
    func fetchGenUiCards(host: RemoteHostProfile, botId: String) async throws -> GenUiCardList
}

public struct GenUiCardList: Sendable, Equatable {
    struct Card: Sendable, Equatable {
        let blockId: String
        let content: [String: JsonValue]

        var isOpen: Bool {
            content["status"] == .string("open")
                && ["approvalId", "submittedValues"].allSatisfy { (content[$0] ?? .null) == .null }
        }
    }

    let botId: String
    let cards: [Card]

    public init?(data: Data, botId: String) {
        guard let text = String(data: data, encoding: .utf8),
              let entries = (try? A2UiLosslessJson.parse(text))?.objectValue?["blocks"]?.arrayValue else { return nil }
        var blockIds: Set<String> = []
        var cards: [Card] = []
        for entry in entries {
            guard let content = entry.objectValue,
                  let owner = content["botId"]?.stringValue, owner.utf8.elementsEqual(botId.utf8),
                  let blockId = content["blockId"]?.stringValue, !blockId.isEmpty,
                  blockIds.insert(blockId).inserted else { return nil }
            if let card = Self.card(blockId: blockId, content: content) { cards.append(card) }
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
        return Card(blockId: blockId, content: content)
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
