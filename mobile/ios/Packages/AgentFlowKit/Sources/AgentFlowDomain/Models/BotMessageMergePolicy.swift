import Foundation

public struct BotChatPageMergeOutput: Sendable, Equatable {
    public let conversationId: String
    public let messages: [BotChatMessage]
    public let shouldReleaseActiveStream: Bool

    public init(
        conversationId: String,
        messages: [BotChatMessage],
        shouldReleaseActiveStream: Bool
    ) {
        self.conversationId = conversationId
        self.messages = messages
        self.shouldReleaseActiveStream = shouldReleaseActiveStream
    }
}

public enum BotMessageMergePolicy {
    public static func normalizedId(_ raw: String?) -> String? {
        guard let raw else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    public static func isFinal(_ phase: BotMessagePhase) -> Bool {
        phase.isFinal
    }

    public static func isTerminalEvent(_ event: BotChatMessageEvent) -> Bool {
        isFinal(event.phase) || (event.phase == .pending && event.isFinal == true)
    }

    public static func isTerminalMessage(_ message: BotChatMessage) -> Bool {
        isFinal(message.phase) || (message.phase == .pending && message.isFinal == true)
    }

    public static func resolveTarget(
        activeBotId: String?,
        activeConversationId: String?,
        requestBotId: String,
        requestConversationId: String?,
        responseConversationId: String?
    ) -> String? {
        guard let activeBot = normalizedId(activeBotId),
              let reqBot = normalizedId(requestBotId),
              reqBot == activeBot else {
            return nil
        }
        let activeConv = normalizedId(activeConversationId)
        let reqConv = normalizedId(requestConversationId)
        guard reqConv == activeConv else {
            return nil
        }
        let respConv = normalizedId(responseConversationId)
        if let reqConv {
            if respConv == nil || respConv == reqConv {
                return reqConv
            }
            return nil
        }
        return respConv
    }

    public static func filterMessages(
        _ messages: [BotChatMessage],
        conversationId targetConversationId: String?
    ) -> [BotChatMessage] {
        guard let target = normalizedId(targetConversationId) else {
            return []
        }
        return messages.filter { normalizedId($0.conversationId) == target }
    }

    public static func matchesConversation(
        eventConversationId: String?,
        activeConversationId: String?
    ) -> Bool {
        guard let eventConv = normalizedId(eventConversationId) else {
            return false
        }
        if let activeConv = normalizedId(activeConversationId) {
            return eventConv == activeConv
        }
        return true
    }

    public static func pick(
        local: BotChatMessage?,
        incoming: BotChatMessage
    ) -> BotChatMessage {
        guard let local else { return incoming }
        let localRevision = local.contentRevision ?? 0
        let incomingRevision = incoming.contentRevision ?? 0
        if incomingRevision != localRevision {
            if incomingRevision > localRevision {
                return preserveAuxiliaryFields(winner: incoming, fallback: local)
            }
            return local
        }
        if isFinal(local.phase) && !isFinal(incoming.phase) {
            return local
        }
        return preserveAuxiliaryFields(winner: incoming, fallback: local)
    }

    public static func pick(
        local: RoomMessage?,
        incoming: RoomMessage
    ) -> RoomMessage {
        guard let local else { return incoming }
        let localRevision = local.contentRevision ?? 0
        let incomingRevision = incoming.contentRevision ?? 0
        if incomingRevision != localRevision {
            if incomingRevision > localRevision {
                return preserveAuxiliaryFields(winner: incoming, fallback: local)
            }
            return local
        }
        let localFinal = isFinal(BotMessagePhase(rawOptional: local.status))
        let incomingFinal = isFinal(BotMessagePhase(rawOptional: incoming.status))
        if localFinal && !incomingFinal {
            return local
        }
        return preserveAuxiliaryFields(winner: incoming, fallback: local)
    }

    private static func sortMessages(_ messages: [BotChatMessage]) -> [BotChatMessage] {
        messages.sorted { lhs, rhs in
            if lhs.seq != rhs.seq { return lhs.seq < rhs.seq }
            let lDate = lhs.createdAt ?? .distantPast
            let rDate = rhs.createdAt ?? .distantPast
            if lDate != rDate { return lDate < rDate }
            return lhs.messageId < rhs.messageId
        }
    }

    public static func mergeMessages(
        existing: [BotChatMessage],
        incoming: [BotChatMessage]
    ) -> [BotChatMessage] {
        var byId: [String: BotChatMessage] = [:]
        for message in existing {
            byId[message.messageId] = message
        }
        for candidate in incoming {
            byId[candidate.messageId] = pick(local: byId[candidate.messageId], incoming: candidate)
        }
        return sortMessages(Array(byId.values))
    }

    public static func findRetractablePendingIds(
        existing: [BotChatMessage],
        incoming: [BotChatMessage]
    ) -> Set<String> {
        guard !existing.isEmpty, !incoming.isEmpty else {
            return []
        }
        let sorted = sortMessages(existing)
        let incomingIds = Set(incoming.map(\.messageId))
        guard let minSeq = incoming.map(\.seq).min(),
              let maxSeq = incoming.map(\.seq).max() else {
            return []
        }
        var candidates: Set<String> = []
        for idx in sorted.indices {
            let assistant = sorted[idx]
            guard assistant.role == .assistant,
                  assistant.phase == .pending,
                  !incomingIds.contains(assistant.messageId),
                  assistant.seq >= minSeq else {
                continue
            }
            candidates.insert(assistant.messageId)
            if idx > 0 {
                let user = sorted[idx - 1]
                if user.role == .user,
                   normalizedId(user.conversationId) == normalizedId(assistant.conversationId),
                   user.seq < assistant.seq,
                   !incomingIds.contains(user.messageId),
                   user.seq >= minSeq {
                    candidates.insert(user.messageId)
                }
            }
        }
        if sorted.contains(where: { !candidates.contains($0.messageId) && $0.seq > maxSeq }) {
            return []
        }
        return candidates
    }

    public static func shouldReleaseStream(
        streamMessageId: String,
        streamConversationId: String,
        mergedMessages: [BotChatMessage],
        terminalEvent: BotChatMessageEvent? = nil
    ) -> Bool {
        guard let targetMessageId = normalizedId(streamMessageId),
              let targetConversationId = normalizedId(streamConversationId) else {
            return false
        }
        if let terminal = terminalEvent,
           isTerminalEvent(terminal),
           normalizedId(terminal.messageId) == targetMessageId,
           normalizedId(terminal.conversationId) == targetConversationId {
            return true
        }
        guard let row = mergedMessages.first(where: { normalizedId($0.messageId) == targetMessageId }) else {
            return false
        }
        return normalizedId(row.conversationId) == targetConversationId && isFinal(row.phase)
    }

    public static func applyPage(
        activeBotId: String?,
        activeConversationId: String?,
        requestBotId: String,
        requestConversationId: String?,
        response: BotChatThread,
        existingMessages: [BotChatMessage],
        activeStreamMessageId: String? = nil,
        terminalEvent: BotChatMessageEvent? = nil
    ) -> BotChatPageMergeOutput? {
        guard let targetConv = resolveTarget(
            activeBotId: activeBotId,
            activeConversationId: activeConversationId,
            requestBotId: requestBotId,
            requestConversationId: requestConversationId,
            responseConversationId: response.conversationId
        ) else {
            return nil
        }
        let scopedIncoming = filterMessages(response.messages, conversationId: targetConv)
        let merged: [BotChatMessage]
        if response.messages.isEmpty {
            merged = []
        } else {
            let scopedExisting = filterMessages(existingMessages, conversationId: targetConv)
            let retractableIds = findRetractablePendingIds(
                existing: scopedExisting,
                incoming: scopedIncoming
            )
            let survivingExisting = retractableIds.isEmpty
                ? scopedExisting
                : scopedExisting.filter { !retractableIds.contains($0.messageId) }
            merged = mergeMessages(existing: survivingExisting, incoming: scopedIncoming)
        }
        let release: Bool
        if let streamMessageId = activeStreamMessageId {
            release = shouldReleaseStream(
                streamMessageId: streamMessageId,
                streamConversationId: targetConv,
                mergedMessages: merged,
                terminalEvent: terminalEvent
            )
        } else {
            release = false
        }
        return BotChatPageMergeOutput(
            conversationId: targetConv,
            messages: merged,
            shouldReleaseActiveStream: release
        )
    }

    private static func preserveAuxiliaryFields(
        winner: BotChatMessage,
        fallback: BotChatMessage
    ) -> BotChatMessage {
        if winner.toolEvents.isEmpty && !fallback.toolEvents.isEmpty {
            return winner.withToolEvents(fallback.toolEvents)
        }
        return winner
    }

    private static func preserveAuxiliaryFields(
        winner: RoomMessage,
        fallback: RoomMessage
    ) -> RoomMessage {
        let preservedTools = (winner.toolEvents.isEmpty && !fallback.toolEvents.isEmpty)
            ? fallback.toolEvents
            : winner.toolEvents
        let preservedDuration = winner.durationMs ?? fallback.durationMs
        if preservedTools != winner.toolEvents || preservedDuration != winner.durationMs {
            return winner.withAuxiliaryFields(toolEvents: preservedTools, durationMs: preservedDuration)
        }
        return winner
    }
}
