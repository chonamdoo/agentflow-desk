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
        messages.filter { $0.role == .assistant && !$0.isError && $0.turnState.isSent }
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

    private struct OpenFence {
        let char: Character
        let count: Int
        let blockquoteDepth: Int
        let maxClosingIndent: Int
    }

    private static func removeCodeBlocks(_ markdown: String) -> String {
        var kept: [String] = []
        var fence: OpenFence?
        for rawLine in markdown.split(separator: "\n", omittingEmptySubsequences: false) {
            let line = String(rawLine)
            if let active = fence {
                if isClosingFence(line, active: active) {
                    fence = nil
                }
                continue
            }
            let (depth, strippedForFence) = stripBlockquotePrefix(line)
            if let opened = consumeInlineFences(strippedForFence, blockquoteDepth: depth, opening: &fence) {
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

    private static func stripBlockquotePrefix(_ line: String) -> (depth: Int, rest: String) {
        var idx = line.startIndex
        var depth = 0
        while idx < line.endIndex {
            var scan = idx
            while scan < line.endIndex, line[scan] == " " || line[scan] == "\t" {
                scan = line.index(after: scan)
            }
            guard scan < line.endIndex, line[scan] == ">" else { break }
            depth += 1
            scan = line.index(after: scan)
            if scan < line.endIndex, line[scan] == " " {
                scan = line.index(after: scan)
            }
            idx = scan
        }
        return (depth, String(line[idx...]))
    }

    private static func leadingIndentWidth(_ text: Substring) -> (width: Int, endIndex: Substring.Index) {
        var idx = text.startIndex
        var width = 0
        while idx < text.endIndex {
            let ch = text[idx]
            if ch == " " {
                width += 1
            } else if ch == "\t" {
                width += 4
            } else {
                break
            }
            idx = text.index(after: idx)
        }
        return (width, idx)
    }

    private static func isClosingFence(_ line: String, active: OpenFence) -> Bool {
        let (depth, stripped) = stripBlockquotePrefix(line)
        guard depth == active.blockquoteDepth else { return false }
        let (indent, idxStart) = leadingIndentWidth(stripped[...])
        guard indent <= active.maxClosingIndent else { return false }
        var idx = idxStart
        var run = 0
        while idx < stripped.endIndex, stripped[idx] == active.char {
            run += 1
            idx = stripped.index(after: idx)
        }
        guard run >= active.count else { return false }
        return stripped[idx...].allSatisfy { $0 == " " || $0 == "\t" || $0 == "\r" }
    }

    private static func consumeInlineFences(
        _ line: String,
        blockquoteDepth: Int,
        opening: inout OpenFence?
    ) -> String? {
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
                let onlyIndentBefore = cursor == line.startIndex
                    && prefix.allSatisfy { $0 == " " || $0 == "\t" }
                let openingIndent = onlyIndentBefore ? leadingIndentWidth(prefix).width : 0
                opening = OpenFence(
                    char: char,
                    count: count,
                    blockquoteDepth: blockquoteDepth,
                    maxClosingIndent: openingIndent <= 3 ? 3 : openingIndent + 3
                )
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
