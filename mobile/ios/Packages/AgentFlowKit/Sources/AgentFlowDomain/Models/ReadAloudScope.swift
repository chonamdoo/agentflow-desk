import Foundation

public enum ReadAloudScope: String, CaseIterable, Sendable {
    case summary
    case full

    public static let key = "agentflow.pref.readAloudScope.v1"

    private static let summaryLength = 220
    private static let summarySentences = 2

    public static func saved(in defaults: UserDefaults) -> ReadAloudScope {
        defaults.string(forKey: key).flatMap(ReadAloudScope.init(rawValue:)) ?? .summary
    }

    public var label: String {
        switch self {
        case .summary: "요약만"
        case .full: "전체"
        }
    }

    public func shortened(_ plain: String) -> String {
        guard self == .summary, plain.utf16.count > Self.summaryLength else { return plain }
        let sentences = plain
            .replacingOccurrences(of: #"(?<=[.!?])\s+"#, with: "\n", options: .regularExpression)
            .components(separatedBy: "\n")
        var spoken = ""
        for sentence in sentences.prefix(Self.summarySentences) {
            let next = spoken.isEmpty ? sentence : "\(spoken) \(sentence)"
            if next.utf16.count > Self.summaryLength { break }
            spoken = next
        }
        return spoken.isEmpty ? Self.cut(plain) : spoken
    }

    private static func cut(_ plain: String) -> String {
        var units = Array(plain.utf16.prefix(summaryLength))
        if let last = units.last, UTF16.isLeadSurrogate(last) { units.removeLast() }
        if let space = units.lastIndex(of: 32), space > summaryLength / 2 { units.removeSubrange(space...) }
        return String(decoding: units, as: UTF16.self)
    }
}
