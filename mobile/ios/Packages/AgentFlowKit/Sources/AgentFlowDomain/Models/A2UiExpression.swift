import Foundation

public enum A2UiExpression {
    private static let depthLimit = 32

    public static func evaluate(_ value: A2UiValue?, model: [String: A2UiValue]) -> A2UiValue? {
        evaluate(value, model: model, depth: 0)
    }

    public static func text(_ value: A2UiValue?, model: [String: A2UiValue]) -> String {
        string(evaluate(value, model: model))
    }

    public static func flag(_ value: A2UiValue?, model: [String: A2UiValue]) -> Bool? {
        guard case .bool(let flag)? = evaluate(value, model: model) else { return nil }
        return flag
    }

    public static func number(_ value: A2UiValue?, model: [String: A2UiValue]) -> Double? {
        number(of: evaluate(value, model: model))
    }

    public static func string(_ value: A2UiValue?) -> String {
        switch value {
        case .string(let text)?: return text
        case .number(let number)?: return canonical(number)
        case .bool(let flag)?: return flag ? "true" : "false"
        default: return ""
        }
    }

    public static func canonical(_ number: Double) -> String {
        guard number.isFinite else { return "" }
        if number == 0 { return "0" }
        if number == number.rounded(), abs(number) < 9_007_199_254_740_992 { return String(Int64(number)) }
        return String(number)
    }

    private static func number(of value: A2UiValue?) -> Double? {
        switch value {
        case .number(let number)?: return number.isFinite ? number : nil
        case .string(let text)?:
            let parsed = Double(text.trimmingCharacters(in: .whitespacesAndNewlines))
            return parsed.flatMap { $0.isFinite ? $0 : nil }
        default: return nil
        }
    }

    private static func evaluate(_ value: A2UiValue?, model: [String: A2UiValue], depth: Int) -> A2UiValue? {
        guard depth <= depthLimit, let value else { return nil }
        guard case .object(let object) = value else { return value }
        if case .string(let path)? = object["@path"] {
            return A2UiJsonPointer.resolve(model, pointer: path)
        }
        guard case .string(let name)? = object["@call"] else { return value }
        var args: [String: A2UiValue] = [:]
        if case .object(let raw)? = object["args"] { args = raw }
        return call(name, args: args, model: model, depth: depth + 1)
    }

    private static func call(_ name: String, args: [String: A2UiValue], model: [String: A2UiValue], depth: Int) -> A2UiValue? {
        func arg(_ key: String) -> A2UiValue? { evaluate(args[key], model: model, depth: depth) }
        switch name {
        case "if":
            guard case .bool(let condition)? = arg("condition") else { return nil }
            return condition ? arg("then") : arg("else")
        case "and", "or":
            guard case .array(let items)? = args["values"], !items.isEmpty else { return nil }
            let flags = items.map { evaluate($0, model: model, depth: depth) }
            let values = flags.compactMap { value -> Bool? in
                guard case .bool(let flag)? = value else { return nil }
                return flag
            }
            guard values.count == items.count else { return nil }
            return .bool(name == "and" ? values.allSatisfy { $0 } : values.contains(true))
        case "not":
            guard case .bool(let flag)? = arg("value") else { return nil }
            return .bool(!flag)
        case "eq", "neq":
            let left = arg("a") ?? arg("left")
            let right = arg("b") ?? arg("right")
            return .bool((left == right) == (name == "eq"))
        case "gt", "gte", "lt", "lte":
            guard let left = number(of: arg("a") ?? arg("left")), let right = number(of: arg("b") ?? arg("right")) else { return nil }
            switch name {
            case "gt": return .bool(left > right)
            case "gte": return .bool(left >= right)
            case "lt": return .bool(left < right)
            default: return .bool(left <= right)
            }
        case "formatString":
            return format(string(arg("value")), args: args, model: model, depth: depth).map(A2UiValue.string)
        case "upper": return .string(string(arg("value")).uppercased())
        case "lower": return .string(string(arg("value")).lowercased())
        case "trim": return .string(string(arg("value")).trimmingCharacters(in: .whitespacesAndNewlines))
        case "pluralize":
            guard let count = number(of: arg("count")), case .string(let other)? = arg("other") else { return nil }
            var template = other
            if count == 0, case .string(let zero)? = arg("zero") { template = zero }
            if count == 1, case .string(let one)? = arg("one") { template = one }
            return .string(template.replacingOccurrences(of: "{count}", with: canonical(count)))
        case "formatNumber", "formatCurrency":
            guard let amount = number(of: arg("value")) else { return nil }
            var grouping = true
            if case .bool(let flag)? = arg("grouping") { grouping = flag }
            let decimals = number(of: arg("decimals")).map { Int(min(max($0, 0), 10)) }
            if name == "formatNumber" { return .string(decimal(amount, decimals: decimals, grouping: grouping)) }
            let code = string(arg("currency"))
            let symbols = ["USD": "$", "KRW": "₩", "EUR": "€", "GBP": "£", "JPY": "¥"]
            let digits = decimals ?? (code == "KRW" || code == "JPY" ? 0 : 2)
            let body = decimal(abs(amount), decimals: digits, grouping: grouping)
            return .string((amount < 0 ? "-" : "") + (symbols[code] ?? "\(code) ") + body)
        case "formatDate":
            var pattern = "yyyy-MM-dd"
            if case .string(let requested)? = arg("format") { pattern = requested }
            return formatted(date: arg("value"), pattern: pattern).map(A2UiValue.string)
        case "required": return .bool(isPresent(arg("value")))
        case "length":
            let count: Int
            switch arg("value") {
            case .string(let text)?: count = text.unicodeScalars.count
            case .array(let items)?: count = items.count
            case .null?, nil: count = 0
            default: return nil
            }
            let minimum = number(of: arg("min")) ?? 0
            let maximum = number(of: arg("max")) ?? .greatestFiniteMagnitude
            return .bool(Double(count) >= minimum && Double(count) <= maximum)
        case "regex":
            guard args["value"] != nil, case .string(let pattern)? = arg("pattern") else { return nil }
            let input = arg("value")
            switch input {
            case .array?, .object?: return nil
            default: return A2UiRegex.matches(pattern, input: string(input)).map(A2UiValue.bool)
            }
        case "email":
            let text = string(arg("value")).trimmingCharacters(in: .whitespacesAndNewlines)
            return .bool(text.wholeMatch(of: /[^@\s]+@[^@\s]+\.[^@\s]+/) != nil)
        case "numeric":
            guard let parsed = number(of: arg("value")) else { return .bool(false) }
            let minimum = number(of: arg("min")) ?? -.greatestFiniteMagnitude
            let maximum = number(of: arg("max")) ?? .greatestFiniteMagnitude
            var integer = false
            if case .bool(let flag)? = arg("integer") { integer = flag }
            return .bool(parsed >= minimum && parsed <= maximum && (!integer || parsed == parsed.rounded()))
        default: return nil
        }
    }

    private static func isPresent(_ value: A2UiValue?) -> Bool {
        switch value {
        case .string(let text)?: return !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        case .bool(let flag)?: return flag
        case .number(let number)?: return number.isFinite
        case .array(let items)?: return !items.isEmpty
        case .object(let object)?: return !object.isEmpty
        default: return false
        }
    }

    private static func format(_ template: String, args: [String: A2UiValue], model: [String: A2UiValue], depth: Int) -> String? {
        var output = ""
        var rest = Substring(template)
        while let open = rest.range(of: "${") {
            let head = rest[rest.startIndex..<open.lowerBound]
            if head.hasSuffix("\\") {
                output += head.dropLast() + "${"
                rest = rest[open.upperBound...]
                continue
            }
            output += head
            guard let close = rest[open.upperBound...].firstIndex(of: "}") else { return nil }
            let name = rest[open.upperBound..<close].trimmingCharacters(in: .whitespacesAndNewlines)
            if name.hasPrefix("/") {
                output += string(A2UiJsonPointer.resolve(model, pointer: name))
            } else if name != "value" {
                output += string(evaluate(args[name], model: model, depth: depth))
            }
            rest = rest[rest.index(after: close)...]
        }
        return output + rest
    }

    private static func decimal(_ value: Double, decimals: Int?, grouping: Bool) -> String {
        let formatter = NumberFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.numberStyle = .decimal
        formatter.roundingMode = .halfUp
        formatter.usesGroupingSeparator = grouping
        formatter.groupingSize = 3
        formatter.groupingSeparator = ","
        formatter.minimumFractionDigits = decimals ?? 0
        formatter.maximumFractionDigits = decimals ?? 10
        return formatter.string(from: NSNumber(value: value)) ?? canonical(value)
    }

    private static func formatted(date value: A2UiValue?, pattern: String) -> String? {
        let parsed: Date?
        switch value {
        case .number(let milliseconds)?:
            parsed = Date(timeIntervalSince1970: milliseconds / 1_000)
        case .string(let text)?:
            let full = ISO8601DateFormatter()
            let day = ISO8601DateFormatter()
            day.formatOptions = [.withFullDate]
            parsed = full.date(from: text) ?? day.date(from: text)
        default:
            parsed = nil
        }
        guard let parsed, pattern.count <= 64 else { return nil }
        let named = [
            "date": "yyyy-MM-dd", "short": "yyyy-MM-dd", "datetime": "yyyy-MM-dd HH:mm",
            "medium": "yyyy-MM-dd HH:mm", "iso": "yyyy-MM-dd'T'HH:mm:ss'Z'", "time": "HH:mm"
        ]
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = TimeZone(secondsFromGMT: 0)
        formatter.dateFormat = named[pattern] ?? pattern
        return formatter.string(from: parsed)
    }
}
