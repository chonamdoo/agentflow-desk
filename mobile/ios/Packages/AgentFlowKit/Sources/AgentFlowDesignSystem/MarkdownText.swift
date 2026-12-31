import AgentFlowDomain
import SwiftUI

public struct MarkdownListItem: Sendable, Equatable {
    public let marker: String
    public let text: String
    public let depth: Int

    public init(marker: String, text: String, depth: Int = 0) {
        self.marker = marker
        self.text = text
        self.depth = depth
    }
}

public enum MarkdownBlock: Sendable, Equatable {
    case paragraph(String)
    case heading(level: Int, text: String)
    case list([MarkdownListItem])
    case table(header: [String], rows: [[String]])
    case code(String)
}

public enum InlineFenceSegment: Equatable, Sendable {
    case text(String)
    case fence(Int)
}

public enum MarkdownBlockParser {
    public static let bulletMarker = "•"

    public static let inlineBlockFenceLanguages: Set<String> = ["a2ui", "genui"]

    public struct TargetFence: Equatable, Sendable {
        public let index: Int
        public let json: String
        public let openLine: Int
        public let closeLine: Int
    }

    public static func targetFences(in text: String) -> [TargetFence] {
        targetFences(inLines: fenceLines(text))
    }

    public static func textWithoutTargetFences(_ text: String) -> String {
        let lines = fenceLines(text)
        var removed = Set<Int>()
        for fence in targetFences(inLines: lines) { removed.formUnion(fence.openLine...fence.closeLine) }
        return lines.enumerated().filter { !removed.contains($0.offset) }.map(\.element).joined(separator: "\n")
    }

    static func targetFences(inLines lines: [String], onCode: (Int, Int) -> Void = { _, _ in }) -> [TargetFence] {
        var result: [TargetFence] = []
        var index = 0
        while index < lines.count {
            guard let open = fenceRun(lines[index]) else {
                index += 1
                continue
            }
            var close = lines.count
            var cursor = index + 1
            while cursor < lines.count {
                if let candidate = fenceRun(lines[cursor]), candidate.marker == open.marker, candidate.length >= open.length,
                   candidate.info.isEmpty {
                    close = cursor
                    break
                }
                cursor += 1
            }
            onCode(index, min(close + 1, lines.count))
            if inlineBlockFenceLanguages.contains(open.info.lowercased()) {
                result.append(TargetFence(
                    index: result.count,
                    json: lines[(index + 1)..<close].joined(separator: "\n"),
                    openLine: index,
                    closeLine: min(close, lines.count - 1)
                ))
            }
            index = close + 1
        }
        return result
    }

    static func fenceLines(_ text: String) -> [String] {
        var lines: [String] = []
        var current = String.UnicodeScalarView()
        for scalar in text.unicodeScalars {
            if scalar == "\n" {
                if current.last == "\r" { current.removeLast() }
                lines.append(String(current))
                current = String.UnicodeScalarView()
            } else {
                current.append(scalar)
            }
        }
        if !current.isEmpty { lines.append(String(current)) }
        return lines
    }

    static func isFenceWhitespace(_ scalar: Unicode.Scalar) -> Bool {
        UnicodeWhiteSpace.contains(scalar)
    }

    private static func fenceRun(_ line: String) -> (marker: Unicode.Scalar, length: Int, info: String)? {
        let body = line.unicodeScalars.drop(while: isFenceWhitespace)
        guard let marker = body.first, marker == "`" || marker == "~" else { return nil }
        let run = body.prefix(while: { $0 == marker })
        guard run.count >= 3 else { return nil }
        let rest = body.dropFirst(run.count)
        if marker == "`", rest.contains("`") { return nil }
        let leading = rest.drop(while: isFenceWhitespace)
        var end = leading.endIndex
        while end > leading.startIndex {
            let before = leading.index(before: end)
            if isFenceWhitespace(leading[before]) { end = before } else { break }
        }
        return (marker, run.count, String(leading[leading.startIndex..<end]))
    }

    private static func tagRanges(in source: NSString, excluding code: [Range<Int>]) -> [Range<Int>] {
        var ranges: [Range<Int>] = []
        var cursor = 0
        var nextCode = 0
        while cursor < source.length {
            let remaining = NSRange(location: cursor, length: source.length - cursor)
            let open = source.range(of: "<a2ui(-json)?>", options: .regularExpression, range: remaining)
            guard open.location != NSNotFound else { break }
            while nextCode < code.count, code[nextCode].upperBound <= open.location { nextCode += 1 }
            if nextCode < code.count, code[nextCode].contains(open.location) {
                cursor = code[nextCode].upperBound
                continue
            }
            guard ranges.count < 8 else { return [] }
            let close = source.substring(with: open) == "<a2ui>" ? "</a2ui>" : "</a2ui-json>"
            let rest = NSRange(location: NSMaxRange(open), length: source.length - NSMaxRange(open))
            let end = source.range(of: close, options: .literal, range: rest)
            guard end.location != NSNotFound else { return [] }
            cursor = NSMaxRange(end)
            ranges.append(open.location..<cursor)
        }
        return ranges
    }

    public static func splitting(_ text: String, replacingA2UiFences replaced: Set<Int>) -> [InlineFenceSegment] {
        let lines = fenceLines(text)
        let source = lines.joined(separator: "\n") as NSString
        var starts: [Int] = []
        var position = 0
        for line in lines {
            starts.append(position)
            position += line.utf16.count + 1
        }
        starts.append(source.length)
        var code: [Range<Int>] = []
        let fences = targetFences(inLines: lines) { start, end in
            code.append(starts[start]..<starts[end])
        }
        var replacements = fences.filter { replaced.contains($0.index) }.map {
            (index: $0.index, range: starts[$0.openLine]..<starts[$0.closeLine + 1])
        }
        if replaced.contains(where: { $0 >= fences.count }), text.utf8.count <= 8 * 65_536 {
            for (offset, range) in tagRanges(in: source, excluding: code).enumerated() {
                let index = fences.count + offset
                if replaced.contains(index) { replacements.append((index, range)) }
            }
        }
        var segments: [InlineFenceSegment] = []
        var cursor = 0
        func flush(upTo end: Int) {
            let content = source.substring(with: NSRange(cursor..<end)).trimmingCharacters(in: .whitespacesAndNewlines)
            if !content.isEmpty { segments.append(.text(content)) }
        }
        for entry in replacements.sorted(by: { $0.range.lowerBound < $1.range.lowerBound }) {
            guard entry.range.lowerBound >= cursor else { continue }
            flush(upTo: entry.range.lowerBound)
            segments.append(.fence(entry.index))
            cursor = entry.range.upperBound
        }
        flush(upTo: source.length)
        return segments
    }

    public static func parse(_ text: String) -> [MarkdownBlock] {
        let lines = normalizedLines(text)
        var blocks: [MarkdownBlock] = []
        var index = 0
        while index < lines.count {
            let line = lines[index]
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            if trimmed.isEmpty {
                index += 1
                continue
            }
            if isFence(trimmed) {
                var body: [String] = []
                index += 1
                while index < lines.count, !isFence(lines[index].trimmingCharacters(in: .whitespaces)) {
                    body.append(lines[index])
                    index += 1
                }
                index += 1
                blocks.append(.code(body.joined(separator: "\n")))
                continue
            }
            if let heading = heading(in: line) {
                blocks.append(heading)
                index += 1
                continue
            }
            if startsTable(lines, at: index) {
                let header = cells(in: line)
                var rows: [[String]] = []
                index += 2
                while index < lines.count, lines[index].trimmingCharacters(in: .whitespaces).hasPrefix("|") {
                    rows.append(cells(in: lines[index]))
                    index += 1
                }
                blocks.append(.table(header: header, rows: rows))
                continue
            }
            if listItem(in: line) != nil {
                var items: [MarkdownListItem] = []
                while index < lines.count, let item = listItem(in: lines[index]) {
                    items.append(item)
                    index += 1
                }
                blocks.append(.list(items))
                continue
            }
            var paragraph: [String] = [line]
            index += 1
            while index < lines.count, continuesParagraph(lines, at: index) {
                paragraph.append(lines[index])
                index += 1
            }
            blocks.append(.paragraph(paragraph.joined(separator: "\n")))
        }
        return blocks
    }

    static func normalizedLines(_ text: String) -> [String] {
        text
            .replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")
            .components(separatedBy: "\n")
    }

    static func isFence(_ trimmedLine: String) -> Bool {
        trimmedLine.hasPrefix("```")
    }

    static func heading(in line: String) -> MarkdownBlock? {
        let body = String(line.drop(while: { $0 == " " || $0 == "\t" }))
        guard let match = body.wholeMatch(of: #/(#{1,3})[ \t]+(.*)/#) else { return nil }
        return .heading(level: match.1.count, text: String(match.2))
    }

    static func listItem(in line: String) -> MarkdownListItem? {
        let leadingSpaces = line.prefix(while: { $0 == " " || $0 == "\t" }).count
        let body = String(line.drop(while: { $0 == " " || $0 == "\t" }))
        guard let match = body.wholeMatch(of: #/([-*]|[0-9]{1,9}[.)])[ \t]+(.*)/#) else { return nil }
        let rawMarker = String(match.1)
        let marker = (rawMarker == "-" || rawMarker == "*") ? bulletMarker : rawMarker
        return MarkdownListItem(marker: marker, text: String(match.2), depth: leadingSpaces / 2)
    }

    static func isSeparatorLine(_ line: String) -> Bool {
        let trimmed = line.trimmingCharacters(in: .whitespaces)
        return !trimmed.isEmpty
            && trimmed.contains("-")
            && trimmed.allSatisfy { $0 == "|" || $0 == "-" || $0 == ":" || $0 == " " || $0 == "\t" }
    }

    static func startsTable(_ lines: [String], at index: Int) -> Bool {
        index + 1 < lines.count
            && lines[index].trimmingCharacters(in: .whitespaces).hasPrefix("|")
            && isSeparatorLine(lines[index + 1])
    }

    static func continuesParagraph(_ lines: [String], at index: Int) -> Bool {
        let line = lines[index]
        let trimmed = line.trimmingCharacters(in: .whitespaces)
        if trimmed.isEmpty || isFence(trimmed) { return false }
        return heading(in: line) == nil && listItem(in: line) == nil && !startsTable(lines, at: index)
    }

    static func cells(in line: String) -> [String] {
        var body = Substring(line.trimmingCharacters(in: .whitespaces))
        if body.hasPrefix("|") { body = body.dropFirst() }
        var cells: [String] = []
        var current = ""
        var inCode = false
        var endedOnSeparator = false
        var index = body.startIndex
        while index < body.endIndex {
            let character = body[index]
            let next = body.index(after: index)
            endedOnSeparator = false
            if character == "\\", !inCode, next < body.endIndex, body[next] == "|" {
                current.append("|")
                index = body.index(after: next)
                continue
            }
            if character == "`" {
                if inCode {
                    inCode = false
                } else if body[next...].firstIndex(of: "`") != nil {
                    inCode = true
                }
            }
            if character == "|", !inCode {
                cells.append(current.trimmingCharacters(in: .whitespaces))
                current = ""
                endedOnSeparator = true
                index = next
                continue
            }
            current.append(character)
            index = next
        }
        if !endedOnSeparator {
            cells.append(current.trimmingCharacters(in: .whitespaces))
        }
        return cells
    }
}

public struct MarkdownInlineSpan: Sendable, Equatable {
    public let text: String
    public let isBold: Bool
    public let isCode: Bool
    public let isMention: Bool
    public let linkURL: URL?

    public init(
        text: String,
        isBold: Bool = false,
        isCode: Bool = false,
        isMention: Bool = false,
        linkURL: URL? = nil
    ) {
        self.text = text
        self.isBold = isBold
        self.isCode = isCode
        self.isMention = isMention
        self.linkURL = linkURL
    }
}

public enum MarkdownInlineParser {
    public static func spans(_ text: String, highlightsMentions: Bool = false) -> [MarkdownInlineSpan] {
        var raw: [MarkdownInlineSpan] = []
        scan(Substring(text), bold: false, into: &raw)
        let merged = merge(raw)
        return highlightsMentions ? merged.flatMap(splitMentions) : merged
    }

    public static func mentionRanges(in text: String) -> [Range<String.Index>] {
        text.ranges(of: #/@[^\s@]+/#)
    }

    public static func attributed(_ spans: [MarkdownInlineSpan], palette: AgentFlowPalette) -> AttributedString {
        var result = AttributedString()
        for span in spans {
            var container = AttributeContainer()
            var intent: InlinePresentationIntent = []
            if span.isBold { intent.insert(.stronglyEmphasized) }
            if span.isCode {
                intent.insert(.code)
                container[AttributeScopes.SwiftUIAttributes.BackgroundColorAttribute.self] = palette.s2
            }
            if !intent.isEmpty {
                container[AttributeScopes.FoundationAttributes.InlinePresentationIntentAttribute.self] = intent
            }
            if span.isMention {
                container[AttributeScopes.SwiftUIAttributes.ForegroundColorAttribute.self] = palette.running
            }
            if let linkURL = span.linkURL {
                container[AttributeScopes.FoundationAttributes.LinkAttribute.self] = linkURL
                container[AttributeScopes.SwiftUIAttributes.ForegroundColorAttribute.self] = palette.running
                container[AttributeScopes.SwiftUIAttributes.UnderlineStyleAttribute.self] = .single
            }
            result.append(AttributedString(span.text, attributes: container))
        }
        return result
    }

    private static func scan(_ text: Substring, bold: Bool, into spans: inout [MarkdownInlineSpan]) {
        var plain = ""
        var index = text.startIndex
        while index < text.endIndex {
            let character = text[index]
            let next = text.index(after: index)
            if character == "`", let close = text[next...].firstIndex(of: "`"), close > next {
                appendPlain(&plain, bold: bold, into: &spans)
                spans.append(MarkdownInlineSpan(text: String(text[next..<close]), isBold: bold, isCode: true))
                index = text.index(after: close)
                continue
            }
            if !bold, text[index...].hasPrefix("**") {
                let contentStart = text.index(index, offsetBy: 2)
                if let close = text[contentStart...].range(of: "**"), close.lowerBound > contentStart {
                    appendPlain(&plain, bold: bold, into: &spans)
                    scan(text[contentStart..<close.lowerBound], bold: true, into: &spans)
                    index = close.upperBound
                    continue
                }
            }
            if character == "[", let link = parseInlineLink(in: text, from: index) {
                appendPlain(&plain, bold: bold, into: &spans)
                spans.append(MarkdownInlineSpan(text: link.label, isBold: bold, linkURL: link.url))
                index = link.end
                continue
            }
            plain.append(character)
            index = next
        }
        appendPlain(&plain, bold: bold, into: &spans)
    }

    private static func parseInlineLink(
        in text: Substring,
        from start: Substring.Index
    ) -> (label: String, url: URL?, end: Substring.Index)? {
        let labelStart = text.index(after: start)
        var cursor = labelStart
        while cursor < text.endIndex {
            let ch = text[cursor]
            if ch == "]" { break }
            if ch == "[" || ch == "\n" || ch == "\r" { return nil }
            cursor = text.index(after: cursor)
        }
        guard cursor < text.endIndex, cursor > labelStart else { return nil }
        let label = String(text[labelStart..<cursor])
        let openParen = text.index(after: cursor)
        guard openParen < text.endIndex, text[openParen] == "(" else { return nil }
        let targetStart = text.index(after: openParen)
        var targetCursor = targetStart
        var depth = 0
        while targetCursor < text.endIndex {
            let ch = text[targetCursor]
            if ch == "\n" || ch == "\r" || ch == " " || ch == "\t" { return nil }
            if ch == "(" {
                depth += 1
            } else if ch == ")" {
                if depth == 0 { break }
                depth -= 1
            }
            targetCursor = text.index(after: targetCursor)
        }
        guard targetCursor < text.endIndex, targetCursor > targetStart else { return nil }
        let rawTarget = String(text[targetStart..<targetCursor])
        guard let resolved = resolveLinkTarget(rawTarget) else { return nil }
        return (label: label, url: resolved, end: text.index(after: targetCursor))
    }

    private static func resolveLinkTarget(_ rawTarget: String) -> URL?? {
        if let colonIndex = rawTarget.firstIndex(of: ":") {
            let prefix = rawTarget[..<colonIndex]
            let suffix = rawTarget[rawTarget.index(after: colonIndex)...]
            let isFileLineRef = prefix.contains(".")
                && suffix.first?.isNumber == true
                && suffix.allSatisfy { $0.isNumber || $0 == ":" || $0 == "-" }
            if isFileLineRef {
                return .some(nil)
            }
            let isScheme = !prefix.isEmpty
                && !prefix.contains("/")
                && !prefix.contains("?")
                && !prefix.contains("#")
                && prefix.first?.isLetter == true
                && prefix.allSatisfy { $0.isLetter || $0.isNumber || $0 == "+" || $0 == "." || $0 == "-" }
            if isScheme {
                let scheme = prefix.lowercased()
                guard scheme == "http" || scheme == "https" || scheme == "mailto",
                      let url = URL(string: rawTarget) else {
                    return nil
                }
                if (scheme == "http" || scheme == "https"), (url.host?.isEmpty ?? true) {
                    return nil
                }
                return .some(url)
            }
        }
        return .some(nil)
    }

    private static func appendPlain(_ plain: inout String, bold: Bool, into spans: inout [MarkdownInlineSpan]) {
        guard !plain.isEmpty else { return }
        spans.append(MarkdownInlineSpan(text: plain, isBold: bold))
        plain = ""
    }

    private static func merge(_ spans: [MarkdownInlineSpan]) -> [MarkdownInlineSpan] {
        var merged: [MarkdownInlineSpan] = []
        for span in spans {
            if let last = merged.last,
               last.linkURL == nil, span.linkURL == nil,
               last.isBold == span.isBold, last.isCode == span.isCode, last.isMention == span.isMention {
                merged[merged.count - 1] = MarkdownInlineSpan(
                    text: last.text + span.text,
                    isBold: span.isBold,
                    isCode: span.isCode,
                    isMention: span.isMention
                )
            } else {
                merged.append(span)
            }
        }
        return merged
    }

    private static func splitMentions(_ span: MarkdownInlineSpan) -> [MarkdownInlineSpan] {
        guard !span.isCode && span.linkURL == nil else { return [span] }
        let ranges = mentionRanges(in: span.text)
        guard !ranges.isEmpty else { return [span] }
        var pieces: [MarkdownInlineSpan] = []
        var cursor = span.text.startIndex
        for range in ranges {
            if cursor < range.lowerBound {
                pieces.append(MarkdownInlineSpan(text: String(span.text[cursor..<range.lowerBound]), isBold: span.isBold))
            }
            pieces.append(MarkdownInlineSpan(text: String(span.text[range]), isBold: span.isBold, isMention: true))
            cursor = range.upperBound
        }
        if cursor < span.text.endIndex {
            pieces.append(MarkdownInlineSpan(text: String(span.text[cursor...]), isBold: span.isBold))
        }
        return pieces
    }
}

public struct MarkdownTableField: Sendable, Equatable {
    public let label: String
    public let value: String

    public init(label: String, value: String) {
        self.label = label
        self.value = value
    }
}

public enum MarkdownTableCards {
    public static func cards(header: [String], rows: [[String]]) -> [[MarkdownTableField]] {
        guard !rows.isEmpty else {
            return [header.enumerated().map { MarkdownTableField(label: "\($0.offset + 1)", value: $0.element) }]
        }
        return rows.map { row in
            row.enumerated().map { column, value in
                let label = column < header.count ? plainLabel(header[column]) : ""
                return MarkdownTableField(label: label.isEmpty ? "\(column + 1)" : label, value: value)
            }
        }
    }

    public static func plainLabel(_ text: String) -> String {
        text
            .replacingOccurrences(of: "**", with: "")
            .replacingOccurrences(of: "`", with: "")
            .trimmingCharacters(in: .whitespaces)
    }
}

struct MarkdownRenderedField: Sendable {
    let label: AttributedString
    let value: AttributedString
}

struct MarkdownRenderedListItem: Sendable {
    let marker: String
    let text: AttributedString
    let depth: Int
}

enum MarkdownRenderedBlock: Sendable {
    case paragraph(AttributedString)
    case heading(AttributedString)
    case list([MarkdownRenderedListItem])
    case tableCards([[MarkdownRenderedField]])
    case code(String)

    static func render(_ blocks: [MarkdownBlock], highlightsMentions: Bool, palette: AgentFlowPalette) -> [MarkdownRenderedBlock] {
        func inline(_ text: String) -> AttributedString {
            MarkdownInlineParser.attributed(
                MarkdownInlineParser.spans(text, highlightsMentions: highlightsMentions),
                palette: palette
            )
        }
        return blocks.map { block in
            switch block {
            case .paragraph(let text):
                return .paragraph(inline(text))
            case .heading(_, let text):
                return .heading(inline(text))
            case .list(let items):
                return .list(items.map { MarkdownRenderedListItem(marker: $0.marker, text: inline($0.text), depth: $0.depth) })
            case .table(let header, let rows):
                return .tableCards(
                    MarkdownTableCards.cards(header: header, rows: rows).map { fields in
                        fields.map { MarkdownRenderedField(label: AttributedString($0.label), value: inline($0.value)) }
                    }
                )
            case .code(let text):
                return .code(text)
            }
        }
    }
}

final class MarkdownRenderCache: @unchecked Sendable {
    struct Key: Hashable {
        let text: String
        let highlightsMentions: Bool
        let isDark: Bool
    }

    static let shared = MarkdownRenderCache(capacity: 256)
    static let maxCacheableCharacters = 16_000

    static func isCacheable(_ text: String) -> Bool {
        text.count <= maxCacheableCharacters
    }

    private let capacity: Int
    private let lock = NSLock()
    private var entries: [Key: [MarkdownRenderedBlock]] = [:]
    private var order: [Key] = []

    init(capacity: Int) {
        self.capacity = capacity
    }

    func rendered(for key: Key, build: () -> [MarkdownRenderedBlock]) -> [MarkdownRenderedBlock] {
        guard Self.isCacheable(key.text) else { return build() }
        lock.lock()
        if let hit = entries[key] {
            lock.unlock()
            return hit
        }
        lock.unlock()
        let value = build()
        lock.lock()
        defer { lock.unlock() }
        if entries[key] == nil {
            entries[key] = value
            order.append(key)
            if order.count > capacity {
                entries.removeValue(forKey: order.removeFirst())
            }
        }
        return value
    }
}

struct MarkdownTableCardsView: View {
    let cards: [[MarkdownRenderedField]]
    let font: Font
    let textColor: Color
    let lineSpacing: CGFloat
    let palette: AgentFlowPalette

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            ForEach(Array(cards.enumerated()), id: \.offset) { _, fields in
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    ForEach(Array(fields.enumerated()), id: \.offset) { _, field in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                            Text(field.label)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                            Text(field.value)
                                .font(font)
                                .foregroundStyle(textColor)
                                .lineSpacing(lineSpacing)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                }
                .padding(AgentFlowSpace.u2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(shape.fill(palette.s2))
                .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            }
        }
    }
}

public struct MarkdownText: View {
    @Environment(\.colorScheme) private var colorScheme
    public let text: String
    private let font: Font
    private let color: Color?
    private let lineSpacing: CGFloat
    public let highlightsMentions: Bool

    public init(
        _ text: String,
        font: Font = AgentFlowFont.body,
        color: Color? = nil,
        lineSpacing: CGFloat = 4,
        highlightsMentions: Bool = false
    ) {
        self.text = UnicodeSafeText.preserveTranscriptBlock(text)
        self.font = font
        self.color = color
        self.lineSpacing = lineSpacing
        self.highlightsMentions = highlightsMentions
    }

    public var blocks: [MarkdownBlock] {
        MarkdownBlockParser.parse(text)
    }

    public var body: some View {
        let isDark = colorScheme == .dark
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let textColor = color ?? palette.fg
        let rendered = MarkdownRenderCache.shared.rendered(
            for: MarkdownRenderCache.Key(text: text, highlightsMentions: highlightsMentions, isDark: isDark)
        ) {
            MarkdownRenderedBlock.render(
                MarkdownBlockParser.parse(text),
                highlightsMentions: highlightsMentions,
                palette: palette
            )
        }
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            ForEach(Array(rendered.enumerated()), id: \.offset) { _, block in
                blockView(block, palette: palette, textColor: textColor)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder
    private func blockView(_ block: MarkdownRenderedBlock, palette: AgentFlowPalette, textColor: Color) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
        switch block {
        case .paragraph(let text):
            Text(text)
                .font(font)
                .foregroundStyle(textColor)
                .lineSpacing(lineSpacing)
                .frame(maxWidth: .infinity, alignment: .leading)

        case .heading(let text):
            Text(text)
                .font(font.weight(.bold))
                .foregroundStyle(textColor)
                .frame(maxWidth: .infinity, alignment: .leading)

        case .list(let items):
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                    HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u1_5) {
                        Text(verbatim: item.marker)
                            .font(font)
                            .foregroundStyle(textColor)
                        Text(item.text)
                            .font(font)
                            .foregroundStyle(textColor)
                            .lineSpacing(lineSpacing)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .padding(.leading, CGFloat(item.depth) * AgentFlowSpace.u3)
                }
            }

        case .tableCards(let cards):
            MarkdownTableCardsView(
                cards: cards,
                font: font,
                textColor: textColor,
                lineSpacing: lineSpacing,
                palette: palette
            )

        case .code(let text):
            Text(verbatim: text)
                .font(AgentFlowFont.monoSmall)
                .foregroundStyle(textColor)
                .lineSpacing(lineSpacing)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(AgentFlowSpace.u2)
                .background(shape.fill(palette.s2))
        }
    }
}
