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

    private mutating func itemBlockSource() throws -> String? {
        var seenItem = false
        var source: String?
        try members { key, reader in
            guard key == "item" else { return try reader.skip() }
            guard !seenItem else { throw Malformed() }
            seenItem = true
            try reader.members { key, reader in
                guard key == "genuiBlocks" else { return try reader.skip() }
                guard source == nil else { throw Malformed() }
                source = try reader.skippedText()
            }
        }
        return source
    }

    private mutating func skip() throws {
        _ = try value(depth: 0)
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

    static func restore(_ event: AgUiEvent, from source: String) throws -> AgUiEvent {
        switch event {
        case .activitySnapshot(let messageId, let activityType, _, let replace, let timestamp):
            guard let content = try parse(source).objectValue?["content"]?.objectValue else { throw Malformed() }
            return .activitySnapshot(
                messageId: messageId, activityType: activityType, content: content, replace: replace, timestamp: timestamp
            )
        case .activityDelta(let messageId, let activityType, let patch, let timestamp):
            guard let raw = try parse(source).objectValue?["patch"]?.arrayValue, raw.count == patch.count else {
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
        return Int64(exactly: double).map(JsonValue.int) ?? .double(double)
    }
}
