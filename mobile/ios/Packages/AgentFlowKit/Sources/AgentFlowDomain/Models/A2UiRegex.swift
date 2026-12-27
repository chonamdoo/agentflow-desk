import Foundation

enum A2UiRegex {
    static let patternLimit = 128
    static let inputLimit = 512
    private static let repeatLimit = 64

    static func matches(_ pattern: String, input: String) -> Bool? {
        guard !pattern.isEmpty, pattern.unicodeScalars.count <= patternLimit,
              input.unicodeScalars.count <= inputLimit, isSafe(pattern),
              let expression = try? NSRegularExpression(pattern: pattern) else { return nil }
        return expression.firstMatch(in: input, range: NSRange(input.startIndex..., in: input)) != nil
    }

    static func isSafe(_ pattern: String) -> Bool {
        guard let atoms = collapsingAtoms(pattern),
              !atoms.contains("\\"), !atoms.contains("["), atoms.firstMatch(of: /\(\?(?!:)/) == nil,
              let counted = collapsingCounts(atoms.replacingOccurrences(of: "(?:", with: "(")),
              !counted.contains("{"), counted.firstMatch(of: /(?:^|[(|^$?*+])[?*+]/) == nil else { return false }
        return hasNoNestedRepeat(counted)
    }

    private static func collapsingAtoms(_ pattern: String) -> String? {
        var output = ""
        var rest = Substring(pattern)
        while let match = rest.firstMatch(of: /\\(.)|\[(\^?)((?:\\.|[^\]\\])*)\]/) {
            if let escaped = match.output.1 {
                if "123456789".contains(escaped) { return nil }
            } else {
                let members = match.output.3 ?? ""
                if members.isEmpty || members.firstMatch(of: /(?:^|[^\\])(?:\\\\)*\\[1-9]/) != nil { return nil }
            }
            output += rest[rest.startIndex..<match.range.lowerBound] + "a"
            rest = rest[match.range.upperBound...]
        }
        return output + rest
    }

    private static func collapsingCounts(_ pattern: String) -> String? {
        var output = ""
        var rest = Substring(pattern)
        while let match = rest.firstMatch(of: /\{([0-9]+)(,([0-9]*))?\}/) {
            guard let low = Int(match.output.1), low <= repeatLimit else { return nil }
            var high: Int? = low
            if match.output.2 != nil {
                let text = match.output.3 ?? ""
                if text.isEmpty {
                    high = nil
                } else {
                    guard let value = Int(text) else { return nil }
                    high = value
                }
            }
            if let high, high > repeatLimit || high < low { return nil }
            output += rest[rest.startIndex..<match.range.lowerBound]
            output += high.map { $0 > 1 ? "*" : "?" } ?? "*"
            rest = rest[match.range.upperBound...]
        }
        return output + rest
    }

    private static func hasNoNestedRepeat(_ pattern: String) -> Bool {
        var groups = [false]
        var isRisky = false
        for character in pattern {
            switch character {
            case "(":
                groups.append(false)
                isRisky = false
            case ")":
                guard groups.count > 1 else { return false }
                isRisky = groups.removeLast()
                if isRisky { groups[groups.count - 1] = true }
            case "*", "+":
                if isRisky { return false }
                groups[groups.count - 1] = true
            default:
                if character == "|" || character == "?" { groups[groups.count - 1] = true }
                isRisky = false
            }
        }
        return groups.count == 1
    }
}
