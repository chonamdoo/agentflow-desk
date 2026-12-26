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
    private var lastResync: Int?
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
        resync: Int = 0,
        answers: [SpokenAnswer]
    ) -> [SpokenAnswer] {
        let opened = openedAt ?? loads
        openedAt = opened
        let resynced = lastResync.map { resync != $0 } ?? false
        lastResync = resync
        if resynced { stoppedAt = loads }
        guard loaded, loads != opened else { return [] }
        if stopped { stoppedAt = loads }
        let quiet = !started || stoppedAt != nil
        started = true
        if !stopped, !resynced, stoppedAt != loads { stoppedAt = nil }
        let fresh = answers.filter { seen.insert($0.id).inserted }
        return quiet ? [] : fresh
    }
}

public enum ReadAloudText {
    private static let htmlTag = #"(?i)</?(?:a|abbr|b|br|code|del|details|div|em|h[1-6]|hr|i|img|kbd|li|mark|ol|p|pre|s|small|span|strong|sub|summary|sup|table|tbody|td|th|thead|tr|u|ul)"#
        + #"(?:\s+[A-Za-z0-9_:-]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'=<>`]+))?)*\s*/?>"#

    private static let spokenAs: [(pattern: String, spoken: String)] = [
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
        let withoutCode = removeCodeBlocks(ReadAloudThinking.removed(from: markdown))
        return spokenAs.reduce(withoutCode) { text, rule in
            text.replacingOccurrences(of: rule.pattern, with: rule.spoken, options: .regularExpression)
        }.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private static func removeCodeBlocks(_ markdown: String) -> String {
        var kept: [String] = []
        var fence: (char: Character, count: Int)?
        for rawLine in markdown.split(separator: "\n", omittingEmptySubsequences: false) {
            let line = String(rawLine)
            if let active = fence {
                if isClosingFence(line, char: active.char, count: active.count) {
                    fence = nil
                }
                continue
            }
            let strippedForFence = stripBlockquotePrefix(line)
            if let opened = consumeInlineFences(strippedForFence, opening: &fence) {
                if fence == nil && isIndentedCodeLine(line) {
                    continue
                }
                kept.append(opened)
            }
        }
        return kept
            .joined(separator: "\n")
            .replacingOccurrences(of: #"(?is)<pre\b[^>]*>[\s\S]*?(?:</pre>|\z)"#, with: " ", options: .regularExpression)
    }

    private static func stripBlockquotePrefix(_ line: String) -> String {
        line.replacingOccurrences(of: #"^\s*(?:>\s*)+"#, with: "", options: .regularExpression)
    }

    private static func isClosingFence(_ line: String, char: Character, count: Int) -> Bool {
        let stripped = stripBlockquotePrefix(line)
        var idx = stripped.startIndex
        while idx < stripped.endIndex, stripped[idx] == " " || stripped[idx] == "\t" {
            idx = stripped.index(after: idx)
        }
        var run = 0
        while idx < stripped.endIndex, stripped[idx] == char {
            run += 1
            idx = stripped.index(after: idx)
        }
        guard run >= count else { return false }
        return stripped[idx...].allSatisfy { $0 == " " || $0 == "\t" || $0 == "\r" }
    }

    private static func consumeInlineFences(_ line: String, opening: inout (char: Character, count: Int)?) -> String? {
        var output = ""
        var cursor = line.startIndex
        while cursor < line.endIndex {
            guard let (start, end, char, count) = nextFenceRun(in: line, from: cursor) else {
                output += line[cursor...]
                return output
            }
            let prefix = line[cursor..<start]
            if let close = nextFenceRun(in: line, from: end, matching: char, minCount: count) {
                output += prefix
                output += " "
                cursor = close.end
            } else {
                opening = (char, count)
                output += prefix
                return output.trimmingCharacters(in: .whitespaces).isEmpty ? nil : output
            }
        }
        return output
    }

    private static func nextFenceRun(
        in line: String,
        from start: String.Index,
        matching required: Character? = nil,
        minCount: Int = 3
    ) -> (start: String.Index, end: String.Index, char: Character, count: Int)? {
        var idx = start
        while idx < line.endIndex {
            let ch = line[idx]
            if (ch == "`" || ch == "~"), required == nil || required == ch {
                var end = idx
                var count = 0
                while end < line.endIndex, line[end] == ch {
                    count += 1
                    end = line.index(after: end)
                }
                if count >= minCount {
                    return (idx, end, ch, count)
                }
                idx = end
            } else {
                idx = line.index(after: idx)
            }
        }
        return nil
    }

    private static func isIndentedCodeLine(_ line: String) -> Bool {
        guard line.hasPrefix("    ") || line.hasPrefix("\t") else { return false }
        return line.range(of: #"^\s*(?:[-*+]|\d+\.)\s+"#, options: .regularExpression) == nil
    }
}
