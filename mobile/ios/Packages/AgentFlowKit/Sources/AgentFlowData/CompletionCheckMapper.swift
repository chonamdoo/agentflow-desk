import AgentFlowAGUI
import AgentFlowDomain
import Foundation

enum CompletionCheckMapper {
    private static let kind = "completion_check"

    static func isChangeEvent(_ payload: [String: JsonValue]?, sessionId: String) -> Bool {
        payload?["sessionId"]?.stringValue == sessionId
            && text(payload?["item"]?.objectValue?["kind"]) == kind
    }

    static func automaticTurnIds(items: [SessionItemDTO], turns: [SessionTurnDTO], sessionId: String) -> Set<String> {
        var ids = Set(turns.filter { $0.kind == kind }.compactMap(\.id))
        for entry in items {
            if let object = checkObject(entry, sessionId: sessionId) { ids.formUnion(autoTurnIds(object)) }
        }
        ids.remove("")
        return ids
    }

    static func isAutomaticMessage(_ entry: SessionItemDTO, automaticTurnIds: Set<String>) -> Bool {
        guard let object = entry.item?.objectValue, text(object["kind"]) == "user_message" else { return false }
        if text(object["input"]?.objectValue?["origin"]) == kind { return true }
        guard let turnId = entry.turnId else { return false }
        return automaticTurnIds.contains(turnId)
    }

    static func map(_ sortedItems: [SessionItemDTO], messageIds: [String?], sessionId: String) -> [CompletionCheck] {
        var order: [String] = []
        var checks: [String: CompletionCheck] = [:]
        var lastMessageId: String?
        for (entry, messageId) in zip(sortedItems, messageIds) {
            lastMessageId = messageId ?? lastMessageId
            guard let object = checkObject(entry, sessionId: sessionId) else { continue }
            let id = text(object["chainId"]) ?? text(object["id"]) ?? "\(entry.turnId ?? "turn")-\(entry.position ?? 0)"
            if checks[id] == nil { order.append(id) }
            checks[id] = CompletionCheck(
                id: id,
                state: text(object["state"]),
                status: text(object["status"]),
                reason: text(object["reason"]),
                stoppedBy: text(object["stoppedBy"]),
                stopDetail: text(object["stopDetail"]),
                returnedCount: object["returnedCount"]?.intValue,
                maxReturns: object["maxReturns"]?.intValue,
                failures: failures(object),
                autoTurnIds: autoTurnIds(object),
                afterMessageId: lastMessageId
            )
        }
        return order.compactMap { checks[$0] }
    }

    static func automaticReturns(
        _ sortedItems: [SessionItemDTO],
        messageIds: [String?],
        automaticTurnIds: Set<String>,
        sessionId: String
    ) -> [AutomaticReturn] {
        let orders = sortedItems.compactMap { checkObject($0, sessionId: sessionId) }.map(autoTurnIds)
        var returns: [AutomaticReturn] = []
        var seen: Set<String> = []
        var lastMessageId: String?
        for (entry, messageId) in zip(sortedItems, messageIds) {
            lastMessageId = messageId ?? lastMessageId
            guard belongs(entry, to: sessionId), isAutomaticMessage(entry, automaticTurnIds: automaticTurnIds) else {
                continue
            }
            let id = text(entry.item?.objectValue?["id"]) ?? "\(entry.turnId ?? "turn")-\(entry.position ?? 0)"
            guard seen.insert(id).inserted else { continue }
            let place = entry.turnId.flatMap { turnId in orders.compactMap { $0.firstIndex(of: turnId) }.last }
            returns.append(AutomaticReturn(id: id, number: place.map { $0 + 1 }, afterMessageId: lastMessageId))
        }
        return returns
    }

    static func usage(_ value: JsonValue?) -> CompletionCheckUsage? {
        guard let object = value?.objectValue, let turns = object["turns"]?.intValue else { return nil }
        let unknownTurns: Int
        switch text(object["usageStatus"]) {
        case "observed"?:
            unknownTurns = 0
        case "partial"?:
            guard let unknown = object["unknownTurns"]?.intValue, unknown > 0, unknown < turns else {
                return CompletionCheckUsage(turns: turns)
            }
            unknownTurns = unknown
        default:
            return CompletionCheckUsage(turns: turns)
        }
        let totals = object["totals"]?.objectValue
        let isPriced = (totals?["unpricedTurns"]?.intValue ?? 0) == 0
        return CompletionCheckUsage(
            turns: turns,
            unknownTurns: unknownTurns,
            totalTokens: totals?["totalTokens"]?.intValue.flatMap { $0 >= 0 ? $0 : nil },
            costUsd: isPriced ? amount(totals?["costUsd"]) : nil
        )
    }

    private static func amount(_ value: JsonValue?) -> Double? {
        switch value {
        case .int(let whole)?: return whole >= 0 ? Double(whole) : nil
        case .double(let cost)?: return cost.isFinite && cost >= 0 ? cost : nil
        default: return nil
        }
    }

    private static func belongs(_ entry: SessionItemDTO, to sessionId: String) -> Bool {
        (entry.sessionId ?? "").isEmpty || entry.sessionId == sessionId
    }

    private static func checkObject(_ entry: SessionItemDTO, sessionId: String) -> [String: JsonValue]? {
        guard belongs(entry, to: sessionId), let object = entry.item?.objectValue, text(object["kind"]) == kind else {
            return nil
        }
        return object
    }

    private static func autoTurnIds(_ object: [String: JsonValue]) -> [String] {
        (object["autoTurnIds"]?.arrayValue ?? []).compactMap { text($0) }
    }

    private static func failures(_ object: [String: JsonValue]) -> [CompletionCheckFailure] {
        (object["failures"]?.arrayValue ?? []).compactMap { value in
            guard let failure = value.objectValue, let command = text(failure["command"]) else { return nil }
            return CompletionCheckFailure(
                command: command,
                exitCode: failure["exitCode"]?.intValue,
                timedOut: failure["timedOut"]?.boolValue == true
            )
        }
    }

    private static func text(_ value: JsonValue?) -> String? {
        guard let trimmed = value?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        return trimmed
    }
}
