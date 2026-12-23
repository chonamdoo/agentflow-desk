import Foundation

struct OutboundSendPreviewWire {
    private let bytes: [UInt8]
    private var index = 0

    static func previews(in body: Data) -> [String: String] {
        var reader = OutboundSendPreviewWire(bytes: Array(body))
        var found: [String: String] = [:]
        reader.members { key, reader in
            guard key == "approvals" || key == "cards" else { return reader.skipValue() }
            reader.elements { reader in
                var approvalId: String?
                var preview: String?
                reader.members { key, reader in
                    let start = reader.index
                    reader.skipValue()
                    let text = String(decoding: reader.bytes[start..<reader.index], as: UTF8.self)
                    if key == "approvalId" { approvalId = Self.string(text) }
                    if key == "sendPreview", text.hasPrefix("{"), text.hasSuffix("}") { preview = text }
                }
                if let approvalId, let preview, found[approvalId] == nil { found[approvalId] = preview }
            }
        }
        return found
    }

    private init(bytes: [UInt8]) {
        self.bytes = bytes
    }

    private static func string(_ text: String) -> String? {
        (try? JSONDecoder().decode([String].self, from: Data("[\(text)]".utf8)))?.first
    }

    private var current: UInt8? { index < bytes.count ? bytes[index] : nil }

    private mutating func skipSpace() {
        while let byte = current, byte == 0x20 || (0x09...0x0D).contains(byte) { index += 1 }
    }

    private mutating func take(_ byte: Character) -> Bool {
        skipSpace()
        guard current == byte.asciiValue else { return false }
        index += 1
        return true
    }

    private mutating func members(_ body: (String, inout OutboundSendPreviewWire) -> Void) {
        guard take("{") else { return skipValue() }
        while !take("}") {
            skipSpace()
            let start = index
            guard current == Character("\"").asciiValue else { return }
            skipString()
            let key = Self.string(String(decoding: bytes[start..<index], as: UTF8.self)) ?? ""
            guard take(":") else { return }
            skipSpace()
            body(key, &self)
            _ = take(",")
        }
    }

    private mutating func elements(_ body: (inout OutboundSendPreviewWire) -> Void) {
        guard take("[") else { return skipValue() }
        while !take("]") {
            guard current != nil else { return }
            let start = index
            body(&self)
            guard index > start else { return }
            _ = take(",")
        }
    }

    private mutating func skipString() {
        index += 1
        while let byte = current {
            index += 1
            if byte == Character("\\").asciiValue, index < bytes.count { index += 1 }
            if byte == Character("\"").asciiValue { return }
        }
    }

    private mutating func skipValue() {
        var depth = 0
        while let byte = current {
            switch Character(UnicodeScalar(byte)) {
            case "\"":
                skipString()
                if depth == 0 { return }
            case "{", "[":
                depth += 1
                index += 1
            case "}", "]":
                if depth == 0 { return }
                depth -= 1
                index += 1
                if depth == 0 { return }
            case ",", " ", "\n", "\r", "\t":
                if depth == 0 { return }
                index += 1
            default:
                index += 1
            }
        }
    }
}
