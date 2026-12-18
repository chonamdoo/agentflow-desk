import Foundation

struct A2UiLosslessJson {
    private struct Malformed: Error {}

    private static let maxDepth = 128
    private static let patchDepth = -2
    private static let envelopeNodes = 64
    private static let escapedByteWidth = 6
    private static let int64Digits = 19
    private static let labelKeys: Set<String> = ["blockId", "title", "fallback"]
    private static let activityEventTypes: Set<String> = ["ACTIVITY_SNAPSHOT", "ACTIVITY_DELTA"]
    private static let eventKeys: Set<String> = [
        "type", "activityType", "messageId", "botId", "content", "patch", "replace", "timestamp"
    ]
    private static let routingKeys = ["messageId", "botId"]

    private enum Scope {
        case plain, record, replay

        func entering(_ key: String) -> Scope {
            guard self == .record, key != "content", key != "a2ui" else { return self }
            return A2UiSurfaceReader.replayKeys.contains(key) ? .replay : .plain
        }

        static func patched(at path: String) -> Scope {
            path.split(separator: "/").reduce(Scope.record) { (scope: Scope, segment: Substring) -> Scope in
                let isPosition = segment == "-" || segment.utf8.allSatisfy { (0x30...0x39).contains($0) }
                return isPosition ? scope : scope.entering(String(segment))
            }
        }
    }

    private let bytes: [UInt8]
    private var index: Int
    private let end: Int
    private var scope: Scope

    private init(_ bytes: [UInt8]) {
        self.init(bytes, range: 0..<bytes.count)
    }

    private init(_ bytes: [UInt8], range: Range<Int>, scope: Scope = .plain) {
        self.bytes = bytes
        index = range.lowerBound
        end = range.upperBound
        self.scope = scope
    }

    static func parse(_ text: String) throws -> JsonValue {
        let bytes = Array(text.utf8)
        return try A2UiLosslessJson(bytes).parse(at: 0..<bytes.count)
    }

    static func sessionBlockSources(in data: Data) throws -> [String?] {
        try sessionBlocks(in: data).sources
    }

    static func sessionBlocks(in data: Data) throws -> (sources: [String?], envelope: Data) {
        var reader = A2UiLosslessJson(Array(data))
        var sources: [String?]?
        var ranges: [Range<Int>] = []
        try reader.members { key, reader in
            guard key == "items" else { return try reader.skip() }
            guard sources == nil else { throw Malformed() }
            var found: [String?] = []
            try reader.elements { reader in
                let item = try reader.itemBlocks()
                found.append(item.source)
                ranges.append(contentsOf: item.ranges)
            }
            sources = found
        }
        try reader.finish()
        var envelope = Data()
        var copied = 0
        for range in ranges {
            envelope.append(contentsOf: reader.bytes[copied..<range.lowerBound])
            envelope.append(contentsOf: "[]".utf8)
            copied = range.upperBound
        }
        envelope.append(contentsOf: reader.bytes[copied...])
        return (sources ?? [], envelope)
    }

    private mutating func itemBlocks() throws -> (source: String?, ranges: [Range<Int>]) {
        var itemCount = 0
        var ranges: [Range<Int>] = []
        try members { key, reader in
            guard key == "item" else { return try reader.skip() }
            itemCount += 1
            try reader.members { key, reader in
                guard key == "genuiBlocks" else { return try reader.skip() }
                ranges.append(try reader.skippedRange())
            }
        }
        guard itemCount == 1, ranges.count == 1 else { return (nil, ranges) }
        return (try? Self.text(bytes[ranges[0]]), ranges)
    }

    struct StoredEntry {
        var blockId: JsonValue?
        var fenceIndex: JsonValue?
        var block: JsonValue?
        var hasObjectBlock = false
        var hasAmbiguousIdentity = false
        var isMalformed = false
        var isAcceptable = true
    }

    static func storedEntries(in text: String) throws -> [StoredEntry] {
        var reader = A2UiLosslessJson(Array(text.utf8))
        var ranges: [Range<Int>] = []
        try reader.elements { reader in ranges.append(try reader.skippedRange()) }
        try reader.finish()
        let source = reader
        return ranges.filter { source.isObject(at: $0) }.map { source.storedEntry(at: $0) }
    }

    private func storedEntry(at range: Range<Int>) -> StoredEntry {
        var reader = A2UiLosslessJson(bytes, range: range)
        var entry = StoredEntry()
        var names: Set<[UInt8]> = []
        var botIds: Set<String> = []
        var remaining = A2UiReplayLimits.replayCost + Self.envelopeNodes
        do {
            try reader.members { key, reader in
                guard names.insert(Array(key.utf8)).inserted else { throw Malformed() }
                let source = try reader.skippedRange()
                let nodes = reader.validNodeCount(at: source, depth: 0)
                remaining -= nodes ?? 0
                switch key {
                case "blockId":
                    entry.blockId = reader.boundedText(at: source)
                case "block":
                    entry.hasObjectBlock = reader.isObject(at: source)
                    let blockIds = reader.memberStrings("blockId", at: source)
                    let blockBotIds = reader.memberStrings("botId", at: source)
                    if blockIds.count > 1 || blockBotIds.count > 1 { entry.hasAmbiguousIdentity = true }
                    botIds.formUnion(blockBotIds.compactMap(Self.exactBotId))
                    if nodes != nil { entry.block = try? reader.parse(at: source, scope: .record) }
                    if entry.block == nil {
                        entry.isAcceptable = false
                        entry.block = reader.rejectionLabels(at: source)
                    }
                default:
                    guard let nodes else { throw Malformed() }
                    if key == "fenceIndex", nodes == 1 { entry.fenceIndex = try reader.parse(at: source) }
                    if key == "botId" {
                        if let botId = Self.exactBotId(reader.string(at: source)) {
                            botIds.insert(botId)
                        } else {
                            entry.isAcceptable = false
                        }
                    }
                }
            }
            try reader.finish()
        } catch {
            return StoredEntry(isMalformed: true)
        }
        if remaining < 0 { entry.isAcceptable = false }
        if botIds.count > 1 { entry.hasAmbiguousIdentity = true }
        return entry
    }

    private static func exactBotId(_ text: String?) -> String? {
        GenUiActivityMapper.exactBotId(text.map(JsonValue.string))
    }

    private func boundedText(at range: Range<Int>) -> JsonValue {
        let limit = A2UiReplayLimits.stringBytes
        guard range.count <= limit * Self.escapedByteWidth + 2, let text = string(at: range),
              text.utf8.count <= limit else { return .null }
        return .string(text)
    }

    private func rejectionLabels(at range: Range<Int>) -> JsonValue? {
        guard isObject(at: range) else { return nil }
        var reader = A2UiLosslessJson(bytes, range: range)
        var labels: [String: JsonValue] = [:]
        try? reader.namedMembers { name, reader in
            let source = try reader.skippedRange()
            guard let name, Self.labelKeys.contains(name), labels[name] == nil else { return }
            labels[name] = reader.boundedText(at: source)
        }
        return .object(labels)
    }

    private func memberStrings(_ key: String, at range: Range<Int>) -> [String?] {
        guard isObject(at: range) else { return [] }
        var reader = A2UiLosslessJson(bytes, range: range)
        var values: [String?] = []
        let unread = reader.scanMembers { name, source, isReadable in
            if name == key { values.append(isReadable ? string(at: source) : nil) }
        }
        guard let unread else { return values }
        return values + strayMembers(key, in: unread.text).map { strayString(at: $0.value) }
    }

    private func strayMembers(_ key: String, in range: Range<Int>) -> [(start: Int, value: Int)] {
        let keyBytes = key.utf8.count * Self.escapedByteWidth + 2
        var found: [(start: Int, value: Int)] = []
        for start in range where bytes[start] == 0x22 {
            var name = A2UiLosslessJson(bytes, range: start..<min(start + keyBytes, range.upperBound))
            guard let text = try? name.string(), text == key else { continue }
            var rest = A2UiLosslessJson(bytes, range: name.index..<range.upperBound)
            rest.skipSpaces()
            guard let next = rest.current, next != 0x2C, next != 0x5D, next != 0x7D else { continue }
            _ = rest.take(0x3A)
            rest.skipSpaces()
            found.append((start: start, value: rest.index))
        }
        return found
    }

    private func strayString(at start: Int) -> String? {
        let window = A2UiReplayLimits.identifierBytes * Self.escapedByteWidth + 2
        var reader = A2UiLosslessJson(bytes, range: start..<min(start + window, end))
        return try? reader.string()
    }

    static func genUiEnvelope(in text: String) -> GenUiEnvelope {
        var reader = A2UiLosslessJson(Array(text.utf8))
        let source = reader
        var fields: [String: [Range<Int>]] = [:]
        var contents: [Range<Int>] = []
        var unusedRanges: [Range<Int>] = []
        var names: Set<[UInt8]> = []
        var occurrences: [String: Int] = [:]
        var hasUniqueNames = true
        let unread = reader.scanMembers { name, range, isReadable in
            if let name {
                if !names.insert(Array(name.utf8)).inserted { hasUniqueNames = false }
                occurrences[name, default: 0] += 1
            } else {
                hasUniqueNames = false
            }
            guard let name, eventKeys.contains(name) else {
                unusedRanges.append(range)
                return
            }
            if name == "content" { contents.append(range) }
            if isReadable { fields[name, default: []].append(range) }
        }
        if let unread {
            for key in routingKeys {
                let strays = source.strayMembers(key, in: unread.text).filter { stray in
                    key != "botId" || unread.lastName != "content" || stray.start >= unread.lastValue.upperBound
                }
                occurrences[key, default: 0] += strays.count
            }
        }
        let isComplete = unread == nil
        func strings(_ key: String) -> [String] { (fields[key] ?? []).compactMap { source.string(at: $0) } }
        func tokens(_ key: String) -> [String] { (fields[key] ?? []).compactMap { source.token(at: $0) } }
        func onlyString(_ key: String) -> String? { occurrences[key] == 1 ? strings(key).first : nil }
        let eventTypes = tokens("type")
        let hasActivityEventType = eventTypes.contains { activityEventTypes.contains($0) }
        let isCutBeforeType = !isComplete && eventTypes.isEmpty
        guard hasActivityEventType || isCutBeforeType else { return .ordinary }
        let hasGenUiType = tokens("activityType").contains { GenUiActivityMapper.isGenUi($0) }
        let hasGenUiId = strings("messageId").contains { $0.utf8.starts(with: GenUiActivityMapper.messageIdPrefix.utf8) }
        let namedTypes = strings("activityType").filter { !$0.isEmpty }.count
        let isUntyped = namedTypes == 0 || namedTypes != occurrences["activityType"]
        let isUntypedGenUi = hasActivityEventType && isUntyped && hasGenUiId
        guard hasGenUiType || isUntypedGenUi else { return .ordinary }

        guard let messageId = onlyString("messageId"), !messageId.isEmpty else { return .untrusted }
        let outerBotId = exactBotId(onlyString("botId"))
        guard occurrences["botId", default: 0] == 0 || outerBotId != nil else { return .untrusted }
        let contentBotIds: [String?] = contents.flatMap { source.memberStrings("botId", at: $0) }.map { exactBotId($0) }
        let botIds = Set((contentBotIds + [outerBotId]).compactMap { $0 })
        guard botIds.count <= 1 else { return .untrusted }
        let botId = botIds.first
        let hidesOwner = outerBotId == nil && contentBotIds.contains { $0 == nil }
        guard isComplete, hasUniqueNames, let type = onlyString("type"), activityEventTypes.contains(type),
              let activityType = onlyString("activityType"), GenUiActivityMapper.isGenUi(activityType),
              let header = source.frameHeader(
                  isSnapshot: type == "ACTIVITY_SNAPSHOT", fields: fields, unusedRanges: unusedRanges
              ) else {
            return .dispatch(GenUiActivityEvent(
                messageId: messageId, botId: botId, hidesOwner: hidesOwner, change: .rejectedUpdate
            ))
        }
        let rejected: GenUiActivityEvent.Change =
            header.isSnapshot && header.replace ? .rejectedSnapshot : .rejectedUpdate
        return .dispatch(GenUiActivityEvent(
            messageId: messageId, activityType: activityType, botId: botId, hidesOwner: hidesOwner,
            change: source.genUiChange(header) ?? rejected, timestamp: header.timestamp
        ))
    }

    private struct FrameHeader {
        let isSnapshot: Bool
        let payload: Range<Int>
        let remainingNodes: Int
        var timestamp: Int64 = 0
        var replace = true
    }

    private func frameHeader(
        isSnapshot: Bool, fields: [String: [Range<Int>]], unusedRanges: [Range<Int>]
    ) -> FrameHeader? {
        let payloadKey = isSnapshot ? "content" : "patch"
        guard let payload = fields[payloadKey]?.first else { return nil }
        let others = fields.filter { $0.key != payloadKey }
        var remaining = A2UiReplayLimits.replayCost + Self.envelopeNodes
        func fits(_ range: Range<Int>, depth: Int) -> Bool {
            guard let nodes = validNodeCount(at: range, depth: depth) else { return false }
            remaining -= nodes
            return remaining >= 0
        }
        for (key, ranges) in others {
            let depth = key == "patch" ? Self.patchDepth : 0
            for range in ranges {
                guard fits(range, depth: depth) else { return nil }
            }
        }
        for range in unusedRanges {
            guard fits(range, depth: 0) else { return nil }
        }
        var header = FrameHeader(isSnapshot: isSnapshot, payload: payload, remainingNodes: remaining)
        if let range = others["timestamp"]?.first {
            guard let value = exactInteger(at: range) else { return nil }
            header.timestamp = value
        }
        if let range = others["replace"]?.first {
            header.replace = bytes[range].elementsEqual("true".utf8)
            guard header.replace || bytes[range].elementsEqual("false".utf8) else { return nil }
        }
        return header
    }

    private func genUiChange(_ header: FrameHeader) -> GenUiActivityEvent.Change? {
        let depth = header.isSnapshot ? 0 : Self.patchDepth
        guard let nodes = validNodeCount(at: header.payload, depth: depth), nodes <= header.remainingNodes else {
            return nil
        }
        if header.isSnapshot {
            guard let content = (try? parse(at: header.payload, scope: .record))?.objectValue else { return nil }
            return .snapshot(content: content, replace: header.replace)
        }
        guard bytes[header.payload].first == 0x5B else { return nil }
        var reader = A2UiLosslessJson(bytes, range: header.payload)
        var operations: [JsonPatchOp] = []
        do {
            try reader.elements { reader in
                let source = try reader.skippedRange()
                operations.append(try reader.patchOperation(at: source))
            }
        } catch {
            return nil
        }
        return .patch(operations)
    }

    private func patchOperation(at range: Range<Int>) throws -> JsonPatchOp {
        guard isObject(at: range) else { throw Malformed() }
        var reader = A2UiLosslessJson(bytes, range: range)
        var fields: [String: Range<Int>] = [:]
        try reader.members { key, reader in fields[key] = try reader.skippedRange() }
        guard let path = fields["path"].flatMap(string(at:)) else { throw Malformed() }
        let value = try fields["value"].map { try parse(at: $0, scope: .patched(at: path)) }
        switch (fields["op"].flatMap(string(at:)), value) {
        case ("add"?, let value?): return .add(path: path, value: value)
        case ("replace"?, let value?): return .replace(path: path, value: value)
        case ("remove"?, _): return .remove(path: path)
        default: throw Malformed()
        }
    }

    private func exactInteger(at range: Range<Int>) -> Int64? {
        var reader = A2UiLosslessJson(bytes, range: range)
        guard range.count <= A2UiReplayLimits.numberBytes, (try? reader.number()) != nil, reader.current == nil else {
            return nil
        }
        let literal = bytes[range]
        let mantissa = literal.prefix(while: { $0 != 0x65 && $0 != 0x45 }).drop(while: { $0 == 0x2D })
        let exponent = literal.drop(while: { $0 != 0x65 && $0 != 0x45 }).dropFirst()
        let fractionCount = mantissa.drop(while: { $0 != 0x2E }).dropFirst().count
        let written: [UInt8] = mantissa.filter { $0 != 0x2E }
        var digits = Array(written.drop(while: { $0 == 0x30 }))
        guard !digits.isEmpty else { return 0 }
        var scale = Self.exponentValue(exponent) - fractionCount
        while digits.last == 0x30 {
            digits.removeLast()
            scale += 1
        }
        guard scale >= 0, digits.count + scale <= Self.int64Digits else { return nil }
        digits.append(contentsOf: repeatElement(0x30, count: scale))
        return Int64((literal.first == 0x2D ? "-" : "") + String(decoding: digits, as: UTF8.self))
    }

    private func parse(at range: Range<Int>, scope: Scope = .plain) throws -> JsonValue {
        var reader = A2UiLosslessJson(bytes, range: range, scope: scope)
        let value = try reader.value(depth: 0)
        try reader.finish()
        return value
    }

    private func validNodeCount(at range: Range<Int>, depth: Int) -> Int? {
        var reader = A2UiLosslessJson(bytes, range: range)
        do {
            let nodes = try reader.validate(depth: depth)
            try reader.finish()
            return nodes
        } catch {
            return nil
        }
    }

    private func string(at range: Range<Int>) -> String? {
        guard bytes[range].first == 0x22 else { return nil }
        return (try? parse(at: range))?.stringValue
    }

    private func token(at range: Range<Int>) -> String? {
        switch bytes[range].first {
        case 0x22?: return string(at: range)
        case 0x7B?, 0x5B?: return nil
        default: return try? Self.text(bytes[range])
        }
    }

    private func isObject(at range: Range<Int>) -> Bool {
        bytes[range].first == 0x7B
    }

    private static func text(_ source: some Collection<UInt8>) throws -> String {
        let text = String(decoding: source, as: UTF8.self)
        guard text.utf8.elementsEqual(source) else { throw Malformed() }
        return text
    }

    private mutating func finish() throws {
        skipSpaces()
        guard index == end else { throw Malformed() }
    }

    private mutating func skip() throws {
        var closers: [UInt8] = []
        while true {
            skipSpaces()
            guard let byte = current else { throw Malformed() }
            switch byte {
            case 0x22:
                try skipString()
            case 0x7B:
                closers.append(0x7D)
                index += 1
            case 0x5B:
                closers.append(0x5D)
                index += 1
            case 0x7D, 0x5D:
                guard closers.popLast() == byte else { throw Malformed() }
                index += 1
            case 0x2C, 0x3A:
                guard !closers.isEmpty else { throw Malformed() }
                index += 1
            default:
                skipScalar()
            }
            if closers.isEmpty { return }
        }
    }

    private mutating func skipString() throws {
        index += 1
        while let byte = current {
            index += 1
            if byte == 0x22 { return }
            if byte == 0x5C { index += 1 }
        }
        throw Malformed()
    }

    private mutating func skipScalar() {
        while let byte = current {
            switch byte {
            case 0x20, 0x09, 0x0A, 0x0D, 0x22, 0x2C, 0x3A, 0x5B, 0x5D, 0x7B, 0x7D: return
            default: index += 1
            }
        }
    }

    private mutating func skippedRange() throws -> Range<Int> {
        skipSpaces()
        let start = index
        try skip()
        return start..<index
    }

    private mutating func validate(depth: Int) throws -> Int {
        var containers: [(closer: UInt8, names: Set<[UInt8]>)] = []
        var nodes = 0
        while true {
            nodes += 1
            guard depth + containers.count <= A2UiReplayLimits.wireDepth, nodes <= A2UiReplayLimits.replayCost else {
                throw Malformed()
            }
            skipSpaces()
            if take(0x7B) {
                skipSpaces()
                if !take(0x7D) {
                    var names: Set<[UInt8]> = []
                    try uniqueMemberName(in: &names)
                    containers.append((closer: 0x7D, names: names))
                    continue
                }
            } else if take(0x5B) {
                skipSpaces()
                if !take(0x5D) {
                    containers.append((closer: 0x5D, names: []))
                    continue
                }
            } else {
                try finiteScalar()
            }
            while let closer = containers.last?.closer {
                skipSpaces()
                if take(closer) {
                    containers.removeLast()
                    continue
                }
                guard take(0x2C) else { throw Malformed() }
                if closer == 0x7D { try uniqueMemberName(in: &containers[containers.count - 1].names) }
                break
            }
            if containers.isEmpty { return nodes }
        }
    }

    private mutating func uniqueMemberName(in names: inout Set<[UInt8]>) throws {
        let name = try memberName()
        guard names.insert(Array(name.utf8)).inserted else { throw Malformed() }
    }

    private mutating func finiteScalar() throws {
        if case .double(let value) = try scalar(), !value.isFinite { throw Malformed() }
    }

    private mutating func memberName() throws -> String {
        skipSpaces()
        let name = try string()
        skipSpaces()
        guard take(0x3A) else { throw Malformed() }
        return name
    }

    private func readablePrefix(of range: Range<Int>) -> Range<Int> {
        let first = bytes[range.lowerBound]
        if first == 0x22 || first == 0x5B || first == 0x7B { return range }
        let end = range.first { bytes[$0] < 0x20 || bytes[$0] == 0x5C } ?? range.upperBound
        return range.lowerBound..<end
    }

    private mutating func memberNameIfReadable() throws -> String? {
        skipSpaces()
        let start = index
        if let name = try? memberName() { return name }
        index = start
        guard current == 0x22 else { throw Malformed() }
        try skipString()
        skipSpaces()
        guard take(0x3A) else { throw Malformed() }
        return nil
    }

    private mutating func members(_ visit: (String, inout A2UiLosslessJson) throws -> Void) throws {
        try namedMembers { name, reader in
            guard let name else { throw Malformed() }
            try visit(name, &reader)
        }
    }

    private mutating func namedMembers(_ visit: (String?, inout A2UiLosslessJson) throws -> Void) throws {
        skipSpaces()
        guard take(0x7B) else { return try skip() }
        skipSpaces()
        if take(0x7D) { return }
        while true {
            let name = try memberNameIfReadable()
            try visit(name, &self)
            skipSpaces()
            if take(0x7D) { return }
            guard take(0x2C) else { throw Malformed() }
        }
    }

    private struct UnreadMembers {
        let text: Range<Int>
        let lastName: String?
        let lastValue: Range<Int>
    }

    private mutating func scanMembers(_ visit: (String?, Range<Int>, Bool) -> Void) -> UnreadMembers? {
        var start = index
        var lastName: String?
        var lastValue = index..<index
        var isClosed = false
        do {
            skipSpaces()
            guard take(0x7B) else { throw Malformed() }
            skipSpaces()
            isClosed = take(0x7D)
            while !isClosed {
                skipSpaces()
                start = index
                let name = try memberNameIfReadable()
                skipSpaces()
                start = index
                lastName = name
                guard let source = try? skippedRange() else {
                    lastValue = start..<min(index, end)
                    visit(name, start..<end, false)
                    throw Malformed()
                }
                lastValue = readablePrefix(of: source)
                visit(name, lastValue, !lastValue.isEmpty)
                guard lastValue == source else { throw Malformed() }
                if bytes[source.lowerBound] == 0x7B || bytes[source.lowerBound] == 0x5B { start = index }
                skipSpaces()
                isClosed = take(0x7D)
                guard isClosed || take(0x2C) else { throw Malformed() }
            }
            start = index
            try finish()
            return nil
        } catch {
            let isCutAfterValue = !isClosed && index >= end && lastValue.upperBound == start
            return UnreadMembers(
                text: (isCutAfterValue ? lastValue.lowerBound : start)..<end, lastName: lastName, lastValue: lastValue
            )
        }
    }

    private mutating func elements(_ visit: (inout A2UiLosslessJson) throws -> Void) throws {
        skipSpaces()
        guard take(0x5B) else { return try skip() }
        skipSpaces()
        if take(0x5D) { return }
        while true {
            try visit(&self)
            skipSpaces()
            if take(0x5D) { return }
            guard take(0x2C) else { throw Malformed() }
        }
    }

    private var current: UInt8? { index < end ? bytes[index] : nil }

    private mutating func skipSpaces() {
        while let byte = current, byte == 0x20 || byte == 0x09 || byte == 0x0A || byte == 0x0D { index += 1 }
    }

    private mutating func take(_ byte: UInt8) -> Bool {
        guard current == byte else { return false }
        index += 1
        return true
    }

    private mutating func value(depth: Int) throws -> JsonValue {
        guard depth <= Self.maxDepth else { throw Malformed() }
        skipSpaces()
        switch current {
        case 0x7B?: return try object(depth: depth)
        case 0x5B?: return try array(depth: depth)
        default: return try scalar()
        }
    }

    private mutating func scalar() throws -> JsonValue {
        switch current {
        case 0x22?: return .string(try string())
        case 0x74?: return try literal("true", .bool(true))
        case 0x66?: return try literal("false", .bool(false))
        case 0x6E?: return try literal("null", .null)
        default: return try number()
        }
    }

    private mutating func literal(_ text: String, _ value: JsonValue) throws -> JsonValue {
        guard bytes[index..<end].starts(with: text.utf8) else { throw Malformed() }
        index += text.utf8.count
        return value
    }

    private mutating func object(depth: Int) throws -> JsonValue {
        index += 1
        var result: [String: JsonValue] = [:]
        var equivalentSpellings: Set<[UInt8]> = []
        skipSpaces()
        if take(0x7D) { return .object(result) }
        while true {
            let key = try memberName()
            let outer = scope
            scope = outer.entering(key)
            let item = try value(depth: depth + 1)
            scope = outer
            try Self.insert(item, for: key, into: &result, equivalentSpellings: &equivalentSpellings)
            skipSpaces()
            if take(0x7D) { return .object(result) }
            guard take(0x2C) else { throw Malformed() }
        }
    }

    private static func insert(
        _ item: JsonValue,
        for key: String,
        into result: inout [String: JsonValue],
        equivalentSpellings: inout Set<[UInt8]>
    ) throws {
        guard let position = result.index(forKey: key) else {
            result[key] = item
            return
        }
        let existing = result[position].key
        equivalentSpellings.insert(Array(existing.utf8))
        guard equivalentSpellings.insert(Array(key.utf8)).inserted else { throw Malformed() }
        let spelling = A2UiSurfaceReader.isComposed(existing) ? key : existing
        result.remove(at: position)
        result[spelling] = item
    }

    private mutating func array(depth: Int) throws -> JsonValue {
        index += 1
        var result: [JsonValue] = []
        skipSpaces()
        if take(0x5D) { return .array(result) }
        while true {
            result.append(try value(depth: depth + 1))
            skipSpaces()
            if take(0x5D) { return .array(result) }
            guard take(0x2C) else { throw Malformed() }
        }
    }

    private mutating func string() throws -> String {
        guard take(0x22) else { throw Malformed() }
        var decoded: [UInt8] = []
        while let byte = current {
            index += 1
            switch byte {
            case 0x22: return try Self.text(decoded)
            case 0x5C: try escape(into: &decoded)
            case 0x00..<0x20: throw Malformed()
            default: decoded.append(byte)
            }
        }
        throw Malformed()
    }

    private mutating func escape(into decoded: inout [UInt8]) throws {
        guard let byte = current else { throw Malformed() }
        index += 1
        switch byte {
        case 0x22, 0x5C, 0x2F: decoded.append(byte)
        case 0x62: decoded.append(0x08)
        case 0x66: decoded.append(0x0C)
        case 0x6E: decoded.append(0x0A)
        case 0x72: decoded.append(0x0D)
        case 0x74: decoded.append(0x09)
        case 0x75:
            var code = try hexUnit()
            if (0xD800..<0xDC00).contains(code) {
                guard take(0x5C), take(0x75) else { throw Malformed() }
                let low = try hexUnit()
                guard (0xDC00..<0xE000).contains(low) else { throw Malformed() }
                code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00)
            }
            guard let scalar = Unicode.Scalar(code) else { throw Malformed() }
            decoded.append(contentsOf: String(Character(scalar)).utf8)
        default: throw Malformed()
        }
    }

    private mutating func hexUnit() throws -> UInt32 {
        var code: UInt32 = 0
        for _ in 0..<4 {
            guard let byte = current else { throw Malformed() }
            index += 1
            switch byte {
            case 0x30...0x39: code = code * 16 + UInt32(byte - 0x30)
            case 0x41...0x46: code = code * 16 + UInt32(byte - 0x41 + 10)
            case 0x61...0x66: code = code * 16 + UInt32(byte - 0x61 + 10)
            default: throw Malformed()
            }
        }
        return code
    }

    private mutating func digits() throws {
        let start = index
        while let byte = current, (0x30...0x39).contains(byte) { index += 1 }
        guard index > start else { throw Malformed() }
    }

    private mutating func number() throws -> JsonValue {
        let start = index
        _ = take(0x2D)
        if !take(0x30) { try digits() }
        if take(0x2E) { try digits() }
        if take(0x65) || take(0x45) {
            if !take(0x2B) { _ = take(0x2D) }
            try digits()
        }
        guard scope != .replay || index - start <= A2UiReplayLimits.numberBytes else { throw Malformed() }
        let text = String(decoding: bytes[start..<index], as: UTF8.self)
        if let integer = Int64(text) { return .int(integer) }
        guard let double = Double(text) else { throw Malformed() }
        guard let integer = Int64(exactly: double) else { return .double(double) }
        let limit = A2UiReplayLimits.safeInteger
        if (-limit...limit).contains(integer), Self.exceedsSafeInteger(bytes[start..<index]) {
            return .int(integer < 0 ? -limit - 1 : limit + 1)
        }
        return .int(integer)
    }

    private static func exceedsSafeInteger(_ literal: ArraySlice<UInt8>) -> Bool {
        let mantissa = literal.prefix(while: { $0 != 0x65 && $0 != 0x45 }).drop(while: { $0 == 0x2D })
        let exponent = literal.drop(while: { $0 != 0x65 && $0 != 0x45 }).dropFirst()
        let wholeCount = mantissa.prefix(while: { $0 != 0x2E }).count
        let digits: [UInt8] = mantissa.filter { $0 != 0x2E }
        let significant = digits.drop(while: { $0 == 0x30 })
        guard !significant.isEmpty else { return false }
        let integerDigits = wholeCount - (digits.count - significant.count) + exponentValue(exponent)
        let limit = Array(String(A2UiReplayLimits.safeInteger).utf8)
        guard integerDigits == limit.count else { return integerDigits > limit.count }
        var head = Array(significant.prefix(limit.count))
        while head.count < limit.count { head.append(0x30) }
        if head != limit { return limit.lexicographicallyPrecedes(head) }
        return significant.dropFirst(limit.count).contains(where: { $0 != 0x30 })
    }

    private static func exponentValue(_ raw: ArraySlice<UInt8>) -> Int {
        let digits = raw.drop(while: { $0 == 0x2B || $0 == 0x2D || $0 == 0x30 })
        let magnitude = digits.count > 6 ? 1_000_000 : digits.reduce(0) { $0 * 10 + Int($1 - 0x30) }
        return raw.first == 0x2D ? -magnitude : magnitude
    }
}
