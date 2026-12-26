import AgentFlowDomain
import Foundation

public enum NaraInlineReportParser {
    private static let commonReportKeys: Set<String> = ["role", "source", "asOf"]
    private static let kpiReportKeys: Set<String> = commonReportKeys.union(["items"])
    private static let kpiItemKeys: Set<String> = ["label", "value", "unit", "baseline", "delta", "deltaPct"]
    private static let comparisonReportKeys: Set<String> = commonReportKeys.union(["unit", "barBps", "items"])
    private static let comparisonItemKeys: Set<String> = ["label", "value", "barBps"]
    private static let progressReportKeys: Set<String> = commonReportKeys.union(["barBps", "items"])
    private static let progressItemKeys: Set<String> = ["label", "current", "total", "barBps", "display", "isComplete"]
    private static let forgedKeys: Set<String> = ["surfaceTrust", "trustLevel", "approvalId", "approvalToken", "action", "status"]
    private static let authorityTitleMarkers: [String] = ["nara 검증 요약", "agentflow 검증 요약", "actiondescriptor"]
    private static let forbiddenTitleAuthorityPhrases: [String] = [
        "병합 승인",
        "승인 완료",
        "권한 부여",
        "권한 허용",
        "설치 승인",
        "자동 설치",
        "병합 가능",
        "ready_to_merge",
        "ready to merge",
        "server verified",
        "서버 검증 완료",
        "서버 검증 배지",
        "공식 승인",
        "공식 검증",
        "공식 비용",
        "공식비용",
        "공식 토큰",
        "공식토큰",
        "공식 계량",
        "공식계량",
        "공식 청구",
        "공식청구",
        "official billing",
        "official cost",
        "official token",
        "official metering",
        "approve.merge",
        "host_trusted",
        "approval_granted",
        "pre_approved",
        "preapproved",
        "install now"
    ]
    private static let forbiddenGrantPhrase = "grant permission"
    private static let officialKoMeteringTerms: [String] = ["비용", "토큰", "계량", "청구"]
    private static let forbiddenUrlSchemes: [String] = ["http://", "https://", "file://", "ftp://", "ws://", "wss://"]
    private static let credentialAssignKeys: [String] = [
        "password",
        "passwd",
        "passcode",
        "pwd",
        "api_key",
        "api-key",
        "apikey",
        "access_token",
        "access-token",
        "refresh_token",
        "refresh-token",
        "auth_token",
        "auth-token",
        "client_secret",
        "client-secret",
        "private_key",
        "private-key",
        "secret_key",
        "secret-key",
        "secret_access_key",
        "secret-access-key",
        "access_key",
        "access-key",
        "secret",
        "token"
    ]
    private static let benignMetricUnits: Set<String> = [
        "k", "m", "b", "%", "건", "개", "회", "명", "ms", "s", "kb", "mb", "gb"
    ]
    private static let htmlOrUrlPattern = "(?i)(<\\s*/?\\s*(script|iframe|object|embed|svg|img|style|link)\\b|(https?|file|ftp|wss?)://|javascript:|vbscript:|data:text/html)"
    private static let secretPattern = "(?i)(authorization\\s*:\\s*bearer\\s+\\S+|private\\s+key|bearer\\s+[a-z0-9._-]{12,})"
    private static let earlyHundredPercentPattern = "(?<!\\d)100(?:\\.0+)?\\s*%"

    public static func partition(_ blocks: [CoreGenUiBlock]) -> (reports: [CoreGenUiBlock], others: [CoreGenUiBlock]) {
        var seenReportIds = Set<String>()
        var reports: [CoreGenUiBlock] = []
        var others: [CoreGenUiBlock] = []
        for core in blocks {
            if NaraInlineReportContract.isReportPresentation(core.block.presentation) {
                if seenReportIds.insert(core.block.id).inserted {
                    reports.append(core)
                }
            } else {
                others.append(core)
            }
        }
        let hasDecisionOrOtherBlock = others.contains {
            !$0.block.rawKind.hasPrefix("a2ui_rejected:")
        }
        if hasDecisionOrOtherBlock {
            return ([], others)
        }
        return (reports, others)
    }

    public static func hasForbiddenReportContent(
        topLevelKeys: Set<String>,
        block: [String: JsonValue],
        a2ui: [String: JsonValue]?
    ) -> Bool {
        guard topLevelKeys.isDisjoint(with: forgedKeys),
              Set(block.keys).isDisjoint(with: forgedKeys) else {
            return true
        }
        let title = nonNullString(block["title"])?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if isAuthorityTitle(title) || hasHostileOrSecret(title) {
            return true
        }
        if containsForbiddenValue(.object(block)) {
            return true
        }
        if let a2ui, containsForbiddenValue(.object(a2ui)) {
            return true
        }
        return false
    }

    private static func containsForbiddenValue(_ value: JsonValue) -> Bool {
        switch value {
        case .string(let text):
            return hasHostileOrSecret(text)
        case .array(let elements):
            return elements.contains(where: containsForbiddenValue)
        case .object(let dict):
            if !Set(dict.keys).isDisjoint(with: forgedKeys) {
                return true
            }
            return dict.values.contains(where: containsForbiddenValue)
        case .int, .double, .bool, .null:
            return false
        }
    }

    public static func parseFallbackTable(block: [String: JsonValue]) -> NaraInlineReportTableFallback {
        let title = nonNullString(block["title"])?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let columns: [String] = {
            guard case .array(let arr)? = block["columns"] else { return [] }
            return arr.compactMap { nonNullString($0) }
        }()
        let rows: [[String]] = {
            guard case .array(let arr)? = block["rows"] else { return [] }
            return arr.compactMap { rowVal -> [String]? in
                guard case .array(let rowArr) = rowVal else { return nil }
                return rowArr.map { cellVal in
                    switch cellVal {
                    case .string(let s): return s
                    case .int(let i): return String(i)
                    case .double(let d): return NaraInlineReportContract.formatNumber(d)
                    case .bool(let b): return b ? "true" : "false"
                    case .null, .array, .object: return ""
                    }
                }
            }
        }()
        return NaraInlineReportTableFallback(title: title, columns: columns, rows: rows)
    }

    public static func fallbackText(from fallback: NaraInlineReportTableFallback) -> String {
        var lines: [String] = []
        if !fallback.title.isEmpty {
            lines.append(fallback.title)
        }
        if !fallback.columns.isEmpty {
            lines.append(fallback.columns.joined(separator: " | "))
        }
        for row in fallback.rows {
            lines.append(row.joined(separator: " | "))
        }
        return lines.joined(separator: "\n")
    }

    public static func parseReport(
        presentation: String?,
        topLevelKeys: Set<String>,
        block: [String: JsonValue],
        a2ui: [String: JsonValue]?
    ) -> NaraInlineReport? {
        guard presentation?.trimmingCharacters(in: .whitespacesAndNewlines) == NaraInlineReportContract.presentationV1 else {
            return nil
        }
        guard topLevelKeys.isDisjoint(with: forgedKeys) else { return nil }
        guard nonNullString(block["kind"]) == "table" else { return nil }
        guard Set(block.keys).isDisjoint(with: forgedKeys) else { return nil }

        let title = nonNullString(block["title"])?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard scalarCount(title) <= NaraInlineReportContract.maxWireTitleChars,
              !isAuthorityTitle(title),
              !hasHostileOrSecret(title) else { return nil }

        guard let a2ui, isValidSurfaceHeader(a2ui) else { return nil }
        guard case .object(let dataModel)? = a2ui["dataModel"],
              case .object(let report)? = dataModel["report"] else { return nil }
        guard Set(report.keys).isDisjoint(with: forgedKeys) else { return nil }

        guard let role = NaraInlineReportRole.fromWire(nonNullString(report["role"])) else { return nil }
        guard let source = nonNullString(report["source"])?.trimmingCharacters(in: .whitespacesAndNewlines),
              !source.isEmpty,
              scalarCount(source) <= NaraInlineReportContract.maxSourceChars,
              !hasHostileOrSecret(source) else { return nil }

        let asOf: String?
        if let rawAsOfValue = report["asOf"], rawAsOfValue != .null {
            guard let raw = nonNullString(rawAsOfValue)?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !raw.isEmpty,
                  scalarCount(raw) <= NaraInlineReportContract.maxAsOfChars,
                  !hasHostileOrSecret(raw) else { return nil }
            asOf = raw
        } else {
            asOf = nil
        }

        switch role {
        case .kpi:
            return parseKpi(report, source: source, asOf: asOf)
        case .comparison:
            return parseComparison(report, source: source, asOf: asOf)
        case .progress:
            return parseProgress(report, source: source, asOf: asOf)
        case .table:
            return parseTable(report, block: block, source: source, asOf: asOf)
        }
    }

    public static func validateInput(rawJson: Data) -> (ok: Bool, errorCode: String?) {
        guard rawJson.count <= NaraInlineReportContract.maxInputBytes else {
            return (false, "report_too_large")
        }
        guard let parsed = try? JSONDecoder().decode(JsonValue.self, from: rawJson),
              case .object(let obj) = parsed else {
            return (false, "invalid_report")
        }
        if !Set(obj.keys).isDisjoint(with: forgedKeys) {
            return (false, "authority_mimicry")
        }
        let allowedRootKeys: Set<String> = ["version", "title", "source", "asOf", "kpis", "comparison", "progress", "table"]
        if !Set(obj.keys).isSubset(of: allowedRootKeys) {
            return (false, "invalid_report")
        }
        guard let title = nonNullString(obj["title"])?.trimmingCharacters(in: .whitespacesAndNewlines),
              !title.isEmpty,
              scalarCount(title) <= NaraInlineReportContract.maxInputTitleChars else {
            return (false, "invalid_report")
        }
        guard let source = nonNullString(obj["source"])?.trimmingCharacters(in: .whitespacesAndNewlines),
              !source.isEmpty,
              scalarCount(source) <= NaraInlineReportContract.maxSourceChars else {
            return (false, "invalid_report")
        }
        if isAuthorityTitle(title) {
            return (false, "authority_mimicry")
        }
        if hasSecret(title) || hasSecret(source) {
            return (false, "sensitive_content")
        }
        if hasHostileHtmlOrUrl(title) || hasHostileHtmlOrUrl(source) {
            return (false, "invalid_report")
        }

        var sectionCount = 0
        if let kpisVal = obj["kpis"], kpisVal != .null {
            guard case .array(let kpis) = kpisVal, !kpis.isEmpty, kpis.count <= NaraInlineReportContract.maxKpiItems else {
                return (false, "invalid_report")
            }
            for itemVal in kpis {
                guard case .object(let item) = itemVal,
                      let label = nonNullString(item["label"]),
                      let unit = nonNullString(item["unit"]),
                      let value = strictFiniteDouble(item["value"]),
                      abs(value) <= NaraInlineReportContract.maxValueAbs else {
                    return (false, "invalid_report")
                }
                if hasSecret(label) || hasSecret(unit) { return (false, "sensitive_content") }
                if hasHostileHtmlOrUrl(label) || hasHostileHtmlOrUrl(unit) { return (false, "invalid_report") }
            }
            sectionCount += 1
        }
        if let compVal = obj["comparison"], compVal != .null {
            guard case .object(let comp) = compVal,
                  case .array(let items)? = comp["items"],
                  items.count >= NaraInlineReportContract.minComparisonItems,
                  items.count <= NaraInlineReportContract.maxComparisonItems else {
                return (false, "invalid_comparison")
            }
            var seenLabels = Set<String>()
            for itemVal in items {
                guard case .object(let item) = itemVal,
                      let label = nonNullString(item["label"])?.trimmingCharacters(in: .whitespacesAndNewlines),
                      !label.isEmpty,
                      seenLabels.insert(label).inserted,
                      let value = strictFiniteDouble(item["value"]),
                      value >= 0,
                      abs(value) <= NaraInlineReportContract.maxValueAbs else {
                    return (false, "invalid_comparison")
                }
                if hasSecret(label) { return (false, "sensitive_content") }
                if hasHostileHtmlOrUrl(label) { return (false, "invalid_report") }
            }
            sectionCount += 1
        }
        if let progVal = obj["progress"], progVal != .null {
            guard case .array(let progs) = progVal, !progs.isEmpty, progs.count <= NaraInlineReportContract.maxProgressItems else {
                return (false, "invalid_progress")
            }
            for itemVal in progs {
                guard case .object(let item) = itemVal,
                      let label = nonNullString(item["label"]),
                      let current = strictInt64(item["current"]),
                      let total = strictInt64(item["total"]),
                      total >= 1,
                      total <= NaraInlineReportContract.maxProgressTotal,
                      current >= 0,
                      current <= total else {
                    return (false, "invalid_progress")
                }
                if hasSecret(label) { return (false, "sensitive_content") }
                if hasHostileHtmlOrUrl(label) { return (false, "invalid_report") }
            }
            sectionCount += 1
        }
        if let tableVal = obj["table"], tableVal != .null {
            guard case .object(let table) = tableVal,
                  case .array(let colsVal)? = table["columns"],
                  case .array(let rowsVal)? = table["rows"],
                  !colsVal.isEmpty,
                  colsVal.count <= NaraInlineReportContract.maxTableColumns,
                  !rowsVal.isEmpty,
                  rowsVal.count <= NaraInlineReportContract.maxTableRows else {
                return (false, "invalid_table")
            }
            var seenCols = Set<String>()
            var cols: [String] = []
            for colVal in colsVal {
                guard let col = nonNullString(colVal)?.trimmingCharacters(in: .whitespacesAndNewlines),
                      !col.isEmpty,
                      scalarCount(col) <= NaraInlineReportContract.maxColumnChars,
                      seenCols.insert(col).inserted else {
                    return (false, "invalid_table")
                }
                if hasSecret(col) { return (false, "sensitive_content") }
                if hasHostileHtmlOrUrl(col) { return (false, "invalid_report") }
                cols.append(col)
            }
            for rowVal in rowsVal {
                guard case .array(let row) = rowVal, row.count == cols.count else {
                    return (false, "invalid_table")
                }
                for cellVal in row {
                    guard let cell = nonNullString(cellVal),
                          scalarCount(cell) <= NaraInlineReportContract.maxCellChars else {
                        return (false, "invalid_table")
                    }
                    if hasSecret(cell) { return (false, "sensitive_content") }
                    if hasHostileHtmlOrUrl(cell) { return (false, "invalid_report") }
                }
            }
            sectionCount += 1
        }
        guard sectionCount > 0 else {
            return (false, "invalid_report")
        }
        return (true, nil)
    }

    private static func isValidSurfaceHeader(_ a2ui: [String: JsonValue]) -> Bool {
        guard nonNullString(a2ui["version"]) == NaraInlineReportContract.wireVersion,
              nonNullString(a2ui["catalogId"]) == NaraInlineReportContract.catalogId,
              case .array(let components)? = a2ui["components"],
              !components.isEmpty else { return false }
        for element in components {
            guard case .object(let node) = element,
                  let comp = nonNullString(node["component"]),
                  NaraInlineReportContract.allowedComponents.contains(comp) else { return false }
        }
        return true
    }

    private static func parseKpi(_ report: [String: JsonValue], source: String, asOf: String?) -> NaraInlineReport? {
        guard Set(report.keys).isSubset(of: kpiReportKeys),
              case .array(let rawItems)? = report["items"],
              !rawItems.isEmpty,
              rawItems.count <= NaraInlineReportContract.maxKpiItems else { return nil }
        var items: [NaraInlineReportKpiItem] = []
        for el in rawItems {
            guard case .object(let obj) = el,
                  Set(obj.keys).isSubset(of: kpiItemKeys),
                  let label = nonNullString(obj["label"])?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !label.isEmpty,
                  scalarCount(label) <= NaraInlineReportContract.maxLabelChars,
                  !hasHostileOrSecret(label),
                  let unit = nonNullString(obj["unit"])?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !unit.isEmpty,
                  scalarCount(unit) <= NaraInlineReportContract.maxUnitChars,
                  !hasHostileOrSecret(unit),
                  let value = strictFiniteDouble(obj["value"]),
                  abs(value) <= NaraInlineReportContract.maxValueAbs else { return nil }
            let baseline: Double?
            if let bVal = obj["baseline"], bVal != .null {
                guard let b = strictFiniteDouble(bVal), abs(b) <= NaraInlineReportContract.maxValueAbs else { return nil }
                baseline = b
            } else {
                baseline = nil
            }
            let delta: Double?
            if let dVal = obj["delta"], dVal != .null {
                guard baseline != nil, let d = strictFiniteDouble(dVal) else { return nil }
                delta = d
            } else {
                delta = nil
            }
            let deltaPct: Double?
            if let pVal = obj["deltaPct"], pVal != .null {
                guard let baseline, baseline > 0, let p = strictFiniteDouble(pVal) else { return nil }
                deltaPct = p
            } else {
                deltaPct = nil
            }
            items.append(NaraInlineReportKpiItem(label: label, value: value, unit: unit, baseline: baseline, delta: delta, deltaPct: deltaPct))
        }
        return .kpi(source: source, asOf: asOf, items: items)
    }

    private static func parseComparison(_ report: [String: JsonValue], source: String, asOf: String?) -> NaraInlineReport? {
        guard Set(report.keys).isSubset(of: comparisonReportKeys),
              let unit = nonNullString(report["unit"])?.trimmingCharacters(in: .whitespacesAndNewlines),
              !unit.isEmpty,
              scalarCount(unit) <= NaraInlineReportContract.maxUnitChars,
              !hasHostileOrSecret(unit),
              case .array(let barBpsArr)? = report["barBps"],
              case .array(let rawItems)? = report["items"],
              rawItems.count >= NaraInlineReportContract.minComparisonItems,
              rawItems.count <= NaraInlineReportContract.maxComparisonItems,
              barBpsArr.count == rawItems.count else { return nil }
        var barBpsList: [Int] = []
        for el in barBpsArr {
            guard let bps = strictBarBps(el) else { return nil }
            barBpsList.append(bps)
        }
        var seenLabels = Set<String>()
        var items: [NaraInlineReportComparisonItem] = []
        for (index, el) in rawItems.enumerated() {
            guard case .object(let obj) = el,
                  Set(obj.keys).isSubset(of: comparisonItemKeys),
                  let label = nonNullString(obj["label"])?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !label.isEmpty,
                  scalarCount(label) <= NaraInlineReportContract.maxLabelChars,
                  !hasHostileOrSecret(label),
                  seenLabels.insert(label).inserted,
                  let value = strictFiniteDouble(obj["value"]),
                  value >= 0,
                  abs(value) <= NaraInlineReportContract.maxValueAbs,
                  let itemBps = strictBarBps(obj["barBps"]),
                  itemBps == barBpsList[index] else { return nil }
            items.append(NaraInlineReportComparisonItem(label: label, value: value, barBps: itemBps))
        }
        return .comparison(source: source, asOf: asOf, unit: unit, barBps: barBpsList, items: items)
    }

    private static func parseProgress(_ report: [String: JsonValue], source: String, asOf: String?) -> NaraInlineReport? {
        guard Set(report.keys).isSubset(of: progressReportKeys),
              case .array(let barBpsArr)? = report["barBps"],
              case .array(let rawItems)? = report["items"],
              !rawItems.isEmpty,
              rawItems.count <= NaraInlineReportContract.maxProgressItems,
              barBpsArr.count == rawItems.count else { return nil }
        var barBpsList: [Int] = []
        for el in barBpsArr {
            guard let bps = strictBarBps(el) else { return nil }
            barBpsList.append(bps)
        }
        var items: [NaraInlineReportProgressItem] = []
        for (index, el) in rawItems.enumerated() {
            guard case .object(let obj) = el,
                  Set(obj.keys).isSubset(of: progressItemKeys),
                  let label = nonNullString(obj["label"])?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !label.isEmpty,
                  scalarCount(label) <= NaraInlineReportContract.maxLabelChars,
                  !hasHostileOrSecret(label),
                  let current = strictInt64(obj["current"]),
                  let total = strictInt64(obj["total"]),
                  total >= 1,
                  total <= NaraInlineReportContract.maxProgressTotal,
                  current >= 0,
                  current <= total,
                  let itemBps = strictBarBps(obj["barBps"]),
                  itemBps == barBpsList[index],
                  let display = nonNullString(obj["display"])?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !display.isEmpty,
                  !hasHostileOrSecret(display),
                  case .bool(let isComplete)? = obj["isComplete"],
                  isComplete == (current == total) else { return nil }
            if current < total && (itemBps >= NaraInlineReportContract.maxBarBps || display.range(of: earlyHundredPercentPattern, options: .regularExpression) != nil) {
                return nil
            }
            items.append(
                NaraInlineReportProgressItem(
                    label: label,
                    current: current,
                    total: total,
                    barBps: itemBps,
                    display: display,
                    isComplete: isComplete
                )
            )
        }
        return .progress(source: source, asOf: asOf, barBps: barBpsList, items: items)
    }

    private static func parseTable(_ report: [String: JsonValue], block: [String: JsonValue], source: String, asOf: String?) -> NaraInlineReport? {
        guard Set(report.keys).isSubset(of: commonReportKeys) else { return nil }
        let fallback = parseFallbackTable(block: block)
        guard !fallback.columns.isEmpty,
              fallback.columns.count <= NaraInlineReportContract.maxTableColumns,
              !fallback.rows.isEmpty,
              fallback.rows.count <= NaraInlineReportContract.maxTableRows else { return nil }
        var seenCols = Set<String>()
        for col in fallback.columns {
            guard !col.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  scalarCount(col) <= NaraInlineReportContract.maxColumnChars,
                  !hasHostileOrSecret(col),
                  seenCols.insert(col).inserted else { return nil }
        }
        for row in fallback.rows {
            guard row.count == fallback.columns.count else { return nil }
            for cell in row {
                guard scalarCount(cell) <= NaraInlineReportContract.maxCellChars,
                      !hasHostileOrSecret(cell) else { return nil }
            }
        }
        return .table(source: source, asOf: asOf)
    }

    private static func scalarCount(_ text: String) -> Int {
        text.unicodeScalars.count
    }

    private static func normalizeMatchText(_ text: String) -> String {
        text.lowercased().split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
    }

    private static func isNegatedAuthorityPrefix(_ normalized: String, before index: String.Index) -> Bool {
        let prefix = normalized[..<index]
        return prefix.hasSuffix("비")
            || prefix.hasSuffix("un")
            || prefix.hasSuffix("non-")
            || prefix.hasSuffix("non ")
    }

    private static func containsUnnegatedPhrase(_ normalized: String, phrase: String) -> Bool {
        var searchStart = normalized.startIndex
        while searchStart < normalized.endIndex,
              let range = normalized.range(of: phrase, range: searchStart..<normalized.endIndex) {
            let negated = (phrase.hasPrefix("공식") || phrase.hasPrefix("official"))
                && isNegatedAuthorityPrefix(normalized, before: range.lowerBound)
            if !negated {
                return true
            }
            searchStart = range.upperBound
        }
        return false
    }

    private static func hasOfficialKoMeteringSpan(_ normalized: String) -> Bool {
        var searchStart = normalized.startIndex
        while searchStart < normalized.endIndex,
              let range = normalized.range(of: "공식", range: searchStart..<normalized.endIndex) {
            if !isNegatedAuthorityPrefix(normalized, before: range.lowerBound) {
                let clause = String(
                    normalized[range.upperBound...]
                        .prefix(16)
                        .prefix(while: { !",;/.".contains($0) })
                )
                if officialKoMeteringTerms.contains(where: { clause.contains($0) }) {
                    return true
                }
            }
            searchStart = range.upperBound
        }
        return false
    }

    private static func isAuthorityTitle(_ text: String) -> Bool {
        let normalized = normalizeMatchText(text)
        if authorityTitleMarkers.contains(where: { normalized.contains($0) }) {
            return true
        }
        if normalized.contains(forbiddenGrantPhrase) {
            return true
        }
        if forbiddenTitleAuthorityPhrases.contains(where: { containsUnnegatedPhrase(normalized, phrase: $0) }) {
            return true
        }
        return hasOfficialKoMeteringSpan(normalized)
    }

    private static func hasHostileHtmlOrUrl(_ text: String) -> Bool {
        if text.range(of: htmlOrUrlPattern, options: .regularExpression) != nil {
            return true
        }
        let lowered = text.lowercased()
        let compact = String(lowered.filter { !$0.isWhitespace })
        return forbiddenUrlSchemes.contains { lowered.contains($0) || compact.contains($0) }
    }

    private static func isAsciiAlnum(_ ch: Character) -> Bool {
        guard let scalar = ch.unicodeScalars.first, ch.unicodeScalars.count == 1 else { return false }
        let v = scalar.value
        return (0x30...0x39).contains(v) || (0x41...0x5A).contains(v) || (0x61...0x7A).contains(v)
    }

    private static func isAsciiDigit(_ ch: Character) -> Bool {
        guard let scalar = ch.unicodeScalars.first, ch.unicodeScalars.count == 1 else { return false }
        return (0x30...0x39).contains(scalar.value)
    }

    private static func isAsciiWhitespace(_ ch: Character) -> Bool {
        !ch.unicodeScalars.isEmpty && ch.unicodeScalars.allSatisfy { scalar in
            scalar == " " || scalar == "\t" || scalar == "\n" || scalar == "\r" || scalar == "\u{0C}"
        }
    }

    private static func parseMetricNumberEnd(in text: Substring, allowThousands: Bool) -> Substring.Index? {
        if allowThousands {
            var leadCount = 0
            var cur = text.startIndex
            while cur < text.endIndex, isAsciiDigit(text[cur]) {
                leadCount += 1
                cur = text.index(after: cur)
            }
            if (1...3).contains(leadCount), cur < text.endIndex, text[cur] == "," {
                var valid = true
                while cur < text.endIndex, text[cur] == "," {
                    let groupStart = text.index(after: cur)
                    var groupCur = groupStart
                    var groupDigits = 0
                    while groupCur < text.endIndex, groupDigits < 3, isAsciiDigit(text[groupCur]) {
                        groupDigits += 1
                        groupCur = text.index(after: groupCur)
                    }
                    if groupDigits != 3 {
                        valid = false
                        break
                    }
                    cur = groupCur
                }
                if valid {
                    if cur < text.endIndex, isAsciiDigit(text[cur]) {
                        return nil
                    }
                    if cur < text.endIndex, text[cur] == "." {
                        cur = text.index(after: cur)
                        while cur < text.endIndex, isAsciiDigit(text[cur]) {
                            cur = text.index(after: cur)
                        }
                    }
                    return cur
                }
                return nil
            }
        }
        var cur = text.startIndex
        var digitCount = 0
        var dotCount = 0
        while cur < text.endIndex {
            let ch = text[cur]
            if isAsciiDigit(ch) {
                digitCount += 1
                cur = text.index(after: cur)
            } else if ch == "." && dotCount == 0 {
                dotCount += 1
                cur = text.index(after: cur)
            } else {
                break
            }
        }
        return digitCount > 0 ? cur : nil
    }

    private static func isBenignMetricValue(_ val: String, requireUnit: Bool) -> Bool {
        let rest = val.hasPrefix("-") ? val.dropFirst() : val[...]
        guard let numEnd = parseMetricNumberEnd(in: rest, allowThousands: !requireUnit) else {
            return false
        }
        let suffix = String(rest[numEnd...])
        if requireUnit {
            return benignMetricUnits.contains(suffix)
        }
        return suffix.isEmpty || benignMetricUnits.contains(suffix)
    }

    private static func hasCredentialAssignment(_ text: String) -> Bool {
        let lowered = text.lowercased()
        for key in credentialAssignKeys {
            var searchStart = lowered.startIndex
            while searchStart < lowered.endIndex,
                  let range = lowered.range(of: key, range: searchStart..<lowered.endIndex) {
                let pos = range.lowerBound
                let beforeOk: Bool
                let standaloneKey: Bool
                if pos == lowered.startIndex {
                    beforeOk = true
                    standaloneKey = true
                } else {
                    let prev = lowered[lowered.index(before: pos)]
                    beforeOk = !isAsciiAlnum(prev)
                    standaloneKey = prev != "_" && prev != "-"
                }
                var cur = range.upperBound
                if beforeOk, cur < lowered.endIndex {
                    while cur < lowered.endIndex, isAsciiWhitespace(lowered[cur]) {
                        cur = lowered.index(after: cur)
                    }
                    if cur < lowered.endIndex, lowered[cur] == "=" || lowered[cur] == ":" {
                        let sep = lowered[cur]
                        cur = lowered.index(after: cur)
                        while cur < lowered.endIndex, isAsciiWhitespace(lowered[cur]) {
                            cur = lowered.index(after: cur)
                        }
                        let rawVal = lowered[cur...].prefix(while: { !$0.isWhitespace && $0 != "}" && $0 != "]" })
                        let unquoted = trimEdges(rawVal, matching: "\"'")
                        let valClean = trimTrailing(unquoted, matching: ",;")
                        if !valClean.isEmpty {
                            let isExempt: Bool
                            if sep == ":", standaloneKey, !valClean.contains(";") {
                                switch key {
                                case "token":
                                    isExempt = isBenignMetricValue(valClean, requireUnit: false)
                                case "secret":
                                    isExempt = !valClean.contains(",") && isBenignMetricValue(valClean, requireUnit: true)
                                default:
                                    isExempt = false
                                }
                            } else {
                                isExempt = false
                            }
                            if !isExempt {
                                return true
                            }
                        }
                    }
                }
                searchStart = range.upperBound
            }
        }
        return false
    }

    private static func trimEdges(_ slice: Substring, matching chars: String) -> Substring {
        var start = slice.startIndex
        var end = slice.endIndex
        while start < end, chars.contains(slice[start]) {
            start = slice.index(after: start)
        }
        while end > start, chars.contains(slice[slice.index(before: end)]) {
            end = slice.index(before: end)
        }
        return slice[start..<end]
    }

    private static func trimTrailing(_ slice: Substring, matching chars: String) -> String {
        var end = slice.endIndex
        while end > slice.startIndex, chars.contains(slice[slice.index(before: end)]) {
            end = slice.index(before: end)
        }
        return String(slice[slice.startIndex..<end])
    }

    private static func hasSecret(_ text: String) -> Bool {
        text.range(of: secretPattern, options: .regularExpression) != nil
            || hasCredentialAssignment(text)
    }

    private static func hasHostileOrSecret(_ text: String) -> Bool {
        hasHostileHtmlOrUrl(text) || hasSecret(text)
    }

    private static func nonNullString(_ value: JsonValue?) -> String? {
        guard case .string(let s)? = value else { return nil }
        return s
    }

    private static func strictFiniteDouble(_ value: JsonValue?) -> Double? {
        switch value {
        case .int(let i)?: return Double(i)
        case .double(let d)?: return d.isFinite ? d : nil
        default: return nil
        }
    }

    private static func strictInt64(_ value: JsonValue?) -> Int64? {
        if case .int(let i)? = value { return i }
        return nil
    }

    private static func strictBarBps(_ value: JsonValue?) -> Int? {
        guard let raw = strictInt64(value), raw >= 0, raw <= Int64(NaraInlineReportContract.maxBarBps) else {
            return nil
        }
        return Int(raw)
    }
}
