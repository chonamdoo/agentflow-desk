import Foundation

public struct SpokenAnswer: Sendable, Equatable {
    public let id: String
    public let markdown: String

    public init(id: String, markdown: String) {
        self.id = id
        self.markdown = markdown
    }

    public static func all(in messages: [BotChatMessage]) -> [SpokenAnswer] {
        messages.filter {
            $0.role == .assistant && $0.phase != .failed && !$0.phase.isInProgress
                && ($0.phase.isFinal || $0.isFinal != false)
        }.map { SpokenAnswer(id: $0.messageId, markdown: $0.content) }
    }

    public static func all(in messages: [ProjectSessionMessage]) -> [SpokenAnswer] {
        messages.filter { $0.role == .assistant && !$0.isError }
            .map { SpokenAnswer(id: $0.id, markdown: $0.content) }
    }
}

public struct FinishedAnswers: Sendable, Equatable {
    private var conversation: String?
    private var openedAt: Int?
    private var started = false
    private var stoppedAt: Int?
    private var seen: Set<String> = []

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
        loads: Int,
        stopped: Bool = false,
        answers: [SpokenAnswer]
    ) -> [SpokenAnswer] {
        let opened = openedAt ?? loads
        openedAt = opened
        guard loaded, loads != opened else { return [] }
        if stopped { stoppedAt = loads }
        let quiet = !started || stoppedAt != nil
        started = true
        if !stopped, stoppedAt != loads { stoppedAt = nil }
        let fresh = answers.filter { seen.insert($0.id).inserted }
        return quiet ? [] : fresh
    }
}

public enum ReadAloudText {
    private static let htmlTag = #"(?i)</?(?:a|abbr|b|br|code|del|details|div|em|h[1-6]|hr|i|img|kbd|li|mark|ol|p|pre|s|small|span|strong|sub|summary|sup|table|tbody|td|th|thead|tr|u|ul)"#
        + #"(?:\s+[A-Za-z0-9_:-]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'=<>`]+))?)*\s*/?>"#

    private static let spokenAs: [(pattern: String, spoken: String)] = [
        (#"(```|~~~)[\s\S]*?(\1|\z)"#, " "),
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
        (#"<!--[\s\S]*?-->|<https?://[^<>\s]*>"#, " "),
        (htmlTag, " "),
        (#"\s+"#, " ")
    ]

    public static func spoken(_ markdown: String) -> String {
        spokenAs.reduce(ReadAloudThinking.removed(from: markdown)) { text, rule in
            text.replacingOccurrences(of: rule.pattern, with: rule.spoken, options: .regularExpression)
        }.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}
