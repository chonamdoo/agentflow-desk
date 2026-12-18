import Foundation

struct A2UiLosslessJson {
    private struct Malformed: Error {}

    private static let maxDepth = 128

    private let bytes: [UInt8]
    private var index = 0

    private init(_ text: String) {
        bytes = Array(text.utf8)
    }

    private init(data: Data) {
        bytes = Array(data)
    }

    static func sessionBlockSources(in data: Data) throws -> [String?] {
        var reader = A2UiLosslessJson(data: data)
        var sources: [String?]?
        try reader.members { key, reader in
            guard key == "items" else { return try reader.skip() }
            guard sources == nil else { throw Malformed() }
            var found: [String?] = []
            try reader.elements { reader in found.append(try reader.itemBlockSource()) }
            sources = found
        }
        reader.skipSpaces()
        guard reader.index == reader.bytes.count else { throw Malformed() }
        return sources ?? []
    }

    struct StoredEntry {
        var blockId: JsonValue?
        var fenceIndex: JsonValue?
        var block: JsonValue?
        var hasObjectBlock = false
    }

    static func storedEntries(in text: String) throws -> [StoredEntry] {
        var reader = A2UiLosslessJson(text)
        var entries: [String] = []
        try reader.elements { reader in entries.append(try reader.skippedText()) }
        reader.skipSpaces()
        guard reader.index == reader.bytes.count else { throw Malformed() }
        return entries.filter(isObject).compactMap { try? storedEntry(in: $0) }
    }

    private static func storedEntry(in text: String) throws -> StoredEntry {
        var reader = A2UiLosslessJson(text)
        var entry = StoredEntry()
        try reader.members { key, reader in
            let source = try reader.skippedText()
            switch key {
            case "blockId":
                entry.blockId = (try? parse(source)) ?? .array([])
            case "fenceIndex":
                entry.fenceIndex = try? parse(source)
            case "block":
                entry.hasObjectBlock = isObject(source)
                entry.block = try? parse(source)
            default:
                break
            }
        }
        return entry
    }

    private static func isObject(_ text: String) -> Bool {
        text.utf8.first == 0x7B
    }

    private mutating func itemBlockSource() throws -> String? {
        var itemCount = 0
        var sources: [String] = []
        try members { key, reader in
            guard key == "item" else { return try reader.skip() }
            itemCount += 1
            try reader.members { key, reader in
                guard key == "genuiBlocks" else { return try reader.skip() }
                sources.append(try reader.skippedText())
            }
        }
        return itemCount == 1 && sources.count == 1 ? sources[0] : nil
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

    private mutating func skippedText() throws -> String {
        skipSpaces()
        let start = index
        try skip()
        return String(decoding: bytes[start..<index], as: UTF8.self)
    }

    private mutating func members(_ visit: (String, inout A2UiLosslessJson) throws -> Void) throws {
        skipSpaces()
        guard take(0x7B) else { return try skip() }
        skipSpaces()
        if take(0x7D) { return }
        while true {
            skipSpaces()
            let key = try string()
            skipSpaces()
            guard take(0x3A) else { throw Malformed() }
            try visit(key, &self)
            skipSpaces()
            if take(0x7D) { return }
            guard take(0x2C) else { throw Malformed() }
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

    static func parse(_ text: String) throws -> JsonValue {
        var reader = A2UiLosslessJson(text)
        let value = try reader.value(depth: 0)
        reader.skipSpaces()
        guard reader.index == reader.bytes.count else { throw Malformed() }
        return value
    }

    private static func member(_ name: String, of source: String) throws -> JsonValue? {
        var reader = A2UiLosslessJson(source)
        var found: JsonValue?
        try reader.members { key, reader in
            guard key == name else { return try reader.skip() }
            found = try reader.value(depth: 0)
        }
        return found
    }

    private static func isGenUi(_ activityType: String) -> Bool {
        activityType.lowercased() == GenUiActivityMapper.activityType
    }

    static func restore(_ event: AgUiEvent, from source: String) throws -> AgUiEvent {
        switch event {
        case .activitySnapshot(let messageId, let activityType, _, let replace, let timestamp) where isGenUi(activityType):
            guard let content = try member("content", of: source)?.objectValue else { throw Malformed() }
            return .activitySnapshot(
                messageId: messageId, activityType: activityType, content: content, replace: replace, timestamp: timestamp
            )
        case .activityDelta(let messageId, let activityType, let patch, let timestamp) where isGenUi(activityType):
            guard let raw = try member("patch", of: source)?.arrayValue, raw.count == patch.count else {
                throw Malformed()
            }
            let restored = zip(patch, raw).map { operation, entry -> JsonPatchOp in
                guard let value = entry.objectValue?["value"] else { return operation }
                switch operation {
                case .add(let path, _): return .add(path: path, value: value)
                case .replace(let path, _): return .replace(path: path, value: value)
                case .remove: return operation
                }
            }
            return .activityDelta(messageId: messageId, activityType: activityType, patch: restored, timestamp: timestamp)
        default:
            return event
        }
    }

    private var current: UInt8? { index < bytes.count ? bytes[index] : nil }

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
        case 0x22?: return .string(try string())
        case 0x74?: return try literal("true", .bool(true))
        case 0x66?: return try literal("false", .bool(false))
        case 0x6E?: return try literal("null", .null)
        default: return try number()
        }
    }

    private mutating func literal(_ text: String, _ value: JsonValue) throws -> JsonValue {
        guard bytes[index...].starts(with: text.utf8) else { throw Malformed() }
        index += text.utf8.count
        return value
    }

    private mutating func object(depth: Int) throws -> JsonValue {
        index += 1
        var result: [String: JsonValue] = [:]
        skipSpaces()
        if take(0x7D) { return .object(result) }
        while true {
            skipSpaces()
            let key = try string()
            skipSpaces()
            guard take(0x3A) else { throw Malformed() }
            let item = try value(depth: depth + 1)
            Self.insert(item, for: key, into: &result)
            skipSpaces()
            if take(0x7D) { return .object(result) }
            guard take(0x2C) else { throw Malformed() }
        }
    }

    private static func insert(_ item: JsonValue, for key: String, into result: inout [String: JsonValue]) {
        guard let position = result.index(forKey: key) else {
            result[key] = item
            return
        }
        let existing = result[position].key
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
            case 0x22: return String(decoding: decoded, as: UTF8.self)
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
        guard index - start <= A2UiReplayLimits.numberBytes else { return .double(.infinity) }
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
