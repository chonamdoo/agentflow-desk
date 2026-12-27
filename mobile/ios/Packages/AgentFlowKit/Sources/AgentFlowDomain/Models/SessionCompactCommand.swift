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
        let words = String(String.UnicodeScalarView(focus.unicodeScalars.filter {
            $0.properties.isWhitespace || $0.properties.generalCategory != .control
        })).split(whereSeparator: \.isWhitespace)
        return words.joined(separator: " ").utf8.count > Self.maxFocusBytes
    }
}
