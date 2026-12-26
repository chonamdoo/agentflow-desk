import Foundation

public enum NaraInlineReportRole: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case kpi
    case comparison
    case progress
    case table

    public var labelKo: String {
        switch self {
        case .kpi: return "핵심 수치"
        case .comparison: return "비교"
        case .progress: return "진행률"
        case .table: return "표"
        }
    }

    public static func fromWire(_ raw: String?) -> NaraInlineReportRole? {
        guard let normalized = raw?.trimmingCharacters(in: .whitespacesAndNewlines) else { return nil }
        return Self(rawValue: normalized)
    }
}

public struct NaraInlineReportKpiItem: Codable, Sendable, Equatable, Hashable {
    public let label: String
    public let value: Double
    public let unit: String
    public let baseline: Double?
    public let delta: Double?
    public let deltaPct: Double?

    public init(
        label: String,
        value: Double,
        unit: String,
        baseline: Double? = nil,
        delta: Double? = nil,
        deltaPct: Double? = nil
    ) {
        self.label = label
        self.value = value
        self.unit = unit
        self.baseline = baseline
        self.delta = delta
        self.deltaPct = deltaPct
    }
}

public struct NaraInlineReportComparisonItem: Codable, Sendable, Equatable, Hashable {
    public let label: String
    public let value: Double
    public let barBps: Int

    public init(label: String, value: Double, barBps: Int) {
        self.label = label
        self.value = value
        self.barBps = barBps
    }
}

public struct NaraInlineReportProgressItem: Codable, Sendable, Equatable, Hashable {
    public let label: String
    public let current: Int64
    public let total: Int64
    public let barBps: Int
    public let display: String
    public let isComplete: Bool

    public init(
        label: String,
        current: Int64,
        total: Int64,
        barBps: Int,
        display: String,
        isComplete: Bool
    ) {
        self.label = label
        self.current = current
        self.total = total
        self.barBps = barBps
        self.display = display
        self.isComplete = isComplete
    }
}

public struct NaraInlineReportTableFallback: Sendable, Equatable, Hashable {
    public let title: String
    public let columns: [String]
    public let rows: [[String]]

    public init(title: String, columns: [String], rows: [[String]]) {
        self.title = title
        self.columns = columns
        self.rows = rows
    }
}

public enum NaraInlineReport: Codable, Sendable, Equatable, Hashable {
    case kpi(source: String, asOf: String?, items: [NaraInlineReportKpiItem])
    case comparison(source: String, asOf: String?, unit: String, barBps: [Int], items: [NaraInlineReportComparisonItem])
    case progress(source: String, asOf: String?, barBps: [Int], items: [NaraInlineReportProgressItem])
    case table(source: String, asOf: String?)

    public var role: NaraInlineReportRole {
        switch self {
        case .kpi: return .kpi
        case .comparison: return .comparison
        case .progress: return .progress
        case .table: return .table
        }
    }

    public var source: String {
        switch self {
        case .kpi(let source, _, _),
             .comparison(let source, _, _, _, _),
             .progress(let source, _, _, _),
             .table(let source, _):
            return source
        }
    }

    public var asOf: String? {
        switch self {
        case .kpi(_, let asOf, _),
             .comparison(_, let asOf, _, _, _),
             .progress(_, let asOf, _, _),
             .table(_, let asOf):
            return asOf
        }
    }
}

public enum NaraInlineReportContract {
    public static let presentationV1 = "report.v1"
    public static let presentationPrefix = "report."
    public static let catalogId = "agentflow.a2ui.v1"
    public static let wireVersion = "1.0"
    public static let maxBarBps = 10_000
    public static let maxValueAbs = 1_000_000_000_000.0
    public static let maxProgressTotal: Int64 = 1_000_000_000
    public static let maxKpiItems = 4
    public static let minComparisonItems = 2
    public static let maxComparisonItems = 8
    public static let maxProgressItems = 6
    public static let maxTableColumns = 6
    public static let maxTableRows = 12
    public static let maxInputTitleChars = 80
    public static let maxWireTitleChars = 96
    public static let maxSourceChars = 120
    public static let maxAsOfChars = 35
    public static let maxLabelChars = 40
    public static let maxUnitChars = 16
    public static let maxColumnChars = 24
    public static let maxCellChars = 96
    public static let maxInputBytes = 16_384
    public static let maxCompiledBlocksBytes = 98_304
    public static let maxGroupSections = 4
    public static let allowedComponents: Set<String> = ["Card", "Column", "Row", "Text", "Divider"]

    public static func isReportPresentation(_ presentation: String?) -> Bool {
        guard let trimmed = presentation?.trimmingCharacters(in: .whitespacesAndNewlines) else { return false }
        return trimmed.hasPrefix(presentationPrefix)
    }

    public static func clampBarBps(_ value: Int) -> Int {
        min(max(value, 0), maxBarBps)
    }

    public static func barFraction(_ barBps: Int) -> Double {
        Double(clampBarBps(barBps)) / Double(maxBarBps)
    }

    public static func isNumericCell(_ text: String) -> Bool {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        if trimmed == "—" { return true }
        let pattern = "^[+-]?\\d+(?:[.,]\\d+)*(?:\\s*(?:%|ms|s|건/초|건|회|개|KB|MB|GB|bps))?$"
        return trimmed.range(of: pattern, options: .regularExpression) != nil
    }

    public static func formatNumber(_ value: Double) -> String {
        guard value.isFinite else { return "—" }
        let normalized = value == 0.0 ? 0.0 : value
        if abs(normalized) <= maxValueAbs && normalized == floor(normalized) {
            return String(Int64(normalized))
        }
        let formatter = NumberFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.numberStyle = .decimal
        formatter.usesGroupingSeparator = false
        formatter.minimumFractionDigits = 0
        formatter.maximumFractionDigits = 6
        return formatter.string(from: NSNumber(value: normalized)) ?? String(normalized)
    }

    public static func formatValueWithUnit(_ value: Double, unit: String) -> String {
        let number = formatNumber(value)
        let trimmedUnit = unit.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmedUnit.isEmpty ? number : "\(number) \(trimmedUnit)"
    }

    public static func formatSignedDelta(_ value: Double, unit: String) -> String {
        let normalized = value == 0.0 ? 0.0 : value
        let prefix = normalized > 0.0 ? "+" : ""
        let number = formatNumber(normalized)
        let trimmedUnit = unit.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmedUnit.isEmpty ? "\(prefix)\(number)" : "\(prefix)\(number) \(trimmedUnit)"
    }

    public static func formatSignedPct(_ value: Double) -> String {
        let normalized = value == 0.0 ? 0.0 : value
        let prefix = normalized > 0.0 ? "+" : ""
        return "\(prefix)\(String(format: "%.1f", locale: Locale(identifier: "en_US_POSIX"), normalized))%"
    }

    public static func formatAsOf(
        _ raw: String,
        timeZone: TimeZone = .current,
        locale: Locale = Locale(identifier: "ko_KR")
    ) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let isoWithFraction = ISO8601DateFormatter()
        isoWithFraction.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let isoPlain = ISO8601DateFormatter()
        isoPlain.formatOptions = [.withInternetDateTime]
        guard let date = isoWithFraction.date(from: trimmed) ?? isoPlain.date(from: trimmed) else {
            return trimmed
        }
        let formatter = DateFormatter()
        formatter.locale = locale
        formatter.timeZone = timeZone
        formatter.dateFormat = locale.language.languageCode?.identifier == "ko"
            ? "yyyy. M. d. HH:mm"
            : "yyyy-MM-dd HH:mm"
        return formatter.string(from: date)
    }
}
