import Foundation

public struct SpokenAnswer: Sendable, Equatable {
    public let id: String
    public let markdown: String

    public init(id: String, markdown: String) {
        self.id = id
        self.markdown = markdown
    }

    public static func latest(in messages: [BotChatMessage]) -> SpokenAnswer? {
        guard let last = messages.last(where: { $0.role == .assistant || $0.role == .user }),
              last.role == .assistant, last.phase != .failed, !last.phase.isInProgress else { return nil }
        return SpokenAnswer(id: last.messageId, markdown: last.content)
    }

    public static func latest(in messages: [ProjectSessionMessage]) -> SpokenAnswer? {
        guard let last = messages.last(where: { $0.role == .assistant || $0.role == .user }),
              last.role == .assistant, !last.isError else { return nil }
        return SpokenAnswer(id: last.id, markdown: last.content)
    }
}

public struct FinishedAnswers: Sendable, Equatable {
    private var conversation: String?
    private var known = false
    private var lastId: String?
    private var sawAnswering = false

    public init() {}

    public mutating func enter(_ next: String?) -> Bool {
        guard let next, next != conversation else { return false }
        let left = conversation != nil
        if left { self = FinishedAnswers() }
        conversation = next
        return left
    }

    public mutating func next(
        loaded: Bool,
        sending: Bool = false,
        answering: Bool,
        answer: SpokenAnswer?,
        announced: String? = nil
    ) -> SpokenAnswer? {
        if sending { sawAnswering = true }
        guard loaded else { return nil }
        let first = !known
        known = true
        if sending || answering {
            sawAnswering = true
            return nil
        }
        guard let answer, answer.id != lastId else { return nil }
        lastId = answer.id
        guard sawAnswering || (!first && answer.id == announced) else { return nil }
        sawAnswering = false
        return answer
    }
}

public enum ReadAloudText {
    public static let maxCharacters = 220
    public static let maxSentences = 2

    private static let spokenAs: [(pattern: String, spoken: String)] = [
        (#"```[\s\S]*?```"#, " "),
        (#"~~~[\s\S]*?~~~"#, " "),
        (#"(?m)^[ \t]*(?:```|~~~)[\s\S]*"#, " "),
        (#"`([^`]+)`"#, "$1"),
        (#"!\[[^\]]*\]\([^)]*\)"#, " "),
        (#"\[([^\]]+)\]\([^)]*\)"#, "$1"),
        (#"(?m)^\s*\|.*\|\s*$"#, " "),
        (#"(?m)^#{1,6}\s+"#, ""),
        (#"(?m)^\s*[-*+]\s+"#, ""),
        (#"(?m)^\s*\d+\.\s+"#, ""),
        (#"(?m)^\s*>\s?"#, ""),
        (#"(\*\*|__)(.*?)\1"#, "$2"),
        (#"([*_])(.*?)\1"#, "$2"),
        (#"~~(.*?)~~"#, "$1"),
        (#"<[^>]+>"#, " "),
        (#"\s+"#, " ")
    ]

    public static func spoken(_ markdown: String) -> String {
        let plain = spokenAs.reduce(markdown) { text, rule in
            text.replacingOccurrences(of: rule.pattern, with: rule.spoken, options: .regularExpression)
        }.trimmingCharacters(in: .whitespacesAndNewlines)
        guard plain.count > maxCharacters else { return plain }
        let sentences = plain
            .replacingOccurrences(of: #"(?<=[.!?])\s+"#, with: "\n", options: .regularExpression)
            .split(separator: "\n")
        var spoken = ""
        for sentence in sentences.prefix(maxSentences) {
            let next = spoken.isEmpty ? String(sentence) : "\(spoken) \(sentence)"
            if next.count > maxCharacters { break }
            spoken = next
        }
        if !spoken.isEmpty { return spoken }
        let cut = String(plain.prefix(maxCharacters))
        if let space = cut.lastIndex(of: " "), cut.distance(from: cut.startIndex, to: space) > maxCharacters / 2 {
            return String(cut[..<space])
        }
        return cut
    }
}
