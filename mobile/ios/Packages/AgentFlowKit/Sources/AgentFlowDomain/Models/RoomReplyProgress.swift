import Foundation

private struct ReplyField: CodingKey {
    let stringValue: String
    var intValue: Int? { nil }

    init?(stringValue: String) { self.stringValue = stringValue }
    init?(intValue: Int) { return nil }
}

private func replyContainer<Key: CodingKey>(
    _ decoder: Decoder,
    keys: Key.Type,
    required: Set<String>,
    optional: Set<String>
) throws -> KeyedDecodingContainer<Key> {
    let fields = Set(try decoder.container(keyedBy: ReplyField.self).allKeys.map(\.stringValue))
    guard required.isSubset(of: fields), fields.isSubset(of: required.union(optional)) else {
        throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "Invalid reply progress fields"))
    }
    return try decoder.container(keyedBy: keys)
}

public struct RoomReplyProgress: Decodable, Sendable, Hashable {
    public struct Pair: Decodable, Sendable, Hashable {
        public let originMessageId: String
        public let recipientId: String
        public let executed: Bool
        public let handedOff: Bool
        public let replyMessageId: String?
        public let outcome: String?
        public let retryAfter: String?
        public let resolvedAt: Int64?

        private enum CodingKeys: String, CodingKey {
            case originMessageId, recipientId, executed, handedOff, replyMessageId
            case outcome, retryAfter, resolvedAt
        }

        private static let requiredKeys: Set<String> = [
            "originMessageId", "recipientId", "executed", "handedOff", "replyMessageId"
        ]
        private static let optionalKeys: Set<String> = [
            "outcome", "retryAfter", "resolvedAt"
        ]

        public init(from decoder: Decoder) throws {
            let data = try replyContainer(
                decoder,
                keys: CodingKeys.self,
                required: Self.requiredKeys,
                optional: Self.optionalKeys
            )
            originMessageId = try data.decode(String.self, forKey: .originMessageId)
            recipientId = try data.decode(String.self, forKey: .recipientId)
            executed = try data.decode(Bool.self, forKey: .executed)
            handedOff = try data.decode(Bool.self, forKey: .handedOff)
            replyMessageId = try data.decode(String?.self, forKey: .replyMessageId)
            outcome = try data.decodeIfPresent(String.self, forKey: .outcome)
            retryAfter = try data.decodeIfPresent(String.self, forKey: .retryAfter)
            resolvedAt = try data.decodeIfPresent(Int64.self, forKey: .resolvedAt)
        }

        public func label(name: String) -> String {
            var parts = [name]
            if executed { parts.append("실행 확인") }
            if handedOff { parts.append("인계 확인") }
            parts.append(replyMessageId == nil ? "답장 미확인" : "답장 확인")
            return parts.joined(separator: " · ")
        }
    }

    public let chainId: String
    public let complete: Bool
    public let pairs: [Pair]
    public let settled: Bool?
    public let result: String?
    public let answeredCount: Int?
    public let skippedCount: Int?

    private enum CodingKeys: String, CodingKey {
        case chainId, complete, pairs
        case settled, result, answeredCount, skippedCount
    }

    private static let requiredKeys: Set<String> = ["chainId", "complete", "pairs"]
    private static let optionalKeys: Set<String> = [
        "settled", "result", "answeredCount", "skippedCount"
    ]

    public init(from decoder: Decoder) throws {
        let data = try replyContainer(
            decoder,
            keys: CodingKeys.self,
            required: Self.requiredKeys,
            optional: Self.optionalKeys
        )
        chainId = try data.decode(String.self, forKey: .chainId)
        complete = try data.decode(Bool.self, forKey: .complete)
        pairs = try data.decode([Pair].self, forKey: .pairs)
        settled = try data.decodeIfPresent(Bool.self, forKey: .settled)
        result = try data.decodeIfPresent(String.self, forKey: .result)
        answeredCount = try data.decodeIfPresent(Int.self, forKey: .answeredCount)
        skippedCount = try data.decodeIfPresent(Int.self, forKey: .skippedCount)
    }

    public var label: String {
        let count = pairs.filter { $0.replyMessageId != nil }.count
        return (complete ? "답장 완료 " : "답장 ") + "\(count)/\(pairs.count)"
    }

    public func matches(_ active: String?) -> Bool {
        func valid(_ id: String) -> Bool {
            (1...200).contains(id.utf16.count) && id == id.trimmingCharacters(in: .whitespacesAndNewlines)
                && id != "." && id != ".."
        }
        guard valid(chainId), active == nil || active == chainId, !pairs.isEmpty else { return false }
        var seen = Set<[String]>()
        var replies = Set<String>()
        for pair in pairs {
            guard valid(pair.originMessageId), valid(pair.recipientId),
                  seen.insert([pair.originMessageId, pair.recipientId]).inserted else { return false }
            if let reply = pair.replyMessageId {
                guard valid(reply), reply != pair.originMessageId, pair.executed, replies.insert(reply).inserted else { return false }
            } else if complete { return false }
        }
        return true
    }
}
