import Foundation

public struct SessionCompactCommand: Equatable, Sendable {
    public static let maxFocusBytes = 512

    public let focus: String?

    public init?(_ text: String) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.hasPrefix("/") else { return nil }
        let rest = trimmed.dropFirst()
        let token = rest.prefix { !$0.isWhitespace }
        guard token.lowercased() == "compact" else { return nil }
        let argument = rest.dropFirst(token.count).trimmingCharacters(in: .whitespacesAndNewlines)
        focus = argument.isEmpty ? nil : argument
    }

    public var exceedsFocusLimit: Bool {
        guard let focus else { return false }
        var bytes = 0
        var pendingSpace = false
        for scalar in focus.unicodeScalars {
            let isSpace = scalar.properties.isWhitespace
            let isControl = scalar.properties.generalCategory == .control
            if scalar == "\u{2028}" || scalar == "\u{2029}" {
                pendingSpace = bytes > 0
            } else if (isControl && !isSpace) || Self.invisibleScalars.contains(where: { $0.contains(scalar.value) }) {
                continue
            } else if isSpace || isControl {
                pendingSpace = bytes > 0
            } else {
                bytes += UTF8.width(scalar) + (pendingSpace ? 1 : 0)
                pendingSpace = false
            }
        }
        return bytes > Self.maxFocusBytes
    }

    private static let invisibleScalars: [ClosedRange<UInt32>] = [
        0x061C...0x061C, 0x200B...0x200F, 0x2028...0x202E, 0x2060...0x2060,
        0x2066...0x2069, 0xFEFF...0xFEFF, 0xE0000...0xE007F
    ]
}
