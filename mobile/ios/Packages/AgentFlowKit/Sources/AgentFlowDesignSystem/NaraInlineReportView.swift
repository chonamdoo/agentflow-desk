import AgentFlowDomain
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

public enum NaraInlineReportTableLayout {
    public static func columnWidths(
        headers: [String],
        rows: [[String]],
        numericColumns: [Bool],
        minWidth: CGFloat = AgentFlowSpace.u9,
        maxWidth: CGFloat = AgentFlowSpace.u9 * 3,
        horizontalPadding: CGFloat = AgentFlowSpace.u2
    ) -> [CGFloat] {
        let colCount = max(headers.count, rows.map(\.count).max() ?? 0)
        guard colCount > 0 else { return [] }
        return (0..<colCount).map { colIdx in
            var widest: CGFloat = 0
            if colIdx < headers.count {
                widest = max(widest, measureTextWidth(headers[colIdx], bold: true, monospacedDigits: false))
            }
            let isNumeric = colIdx < numericColumns.count ? numericColumns[colIdx] : false
            for row in rows where colIdx < row.count {
                widest = max(widest, measureTextWidth(row[colIdx], bold: false, monospacedDigits: isNumeric))
            }
            let padded = ceil(widest) + horizontalPadding
            return min(max(padded, minWidth), maxWidth)
        }
    }

    public static func numericColumnFlags(headers: [String], rows: [[String]]) -> [Bool] {
        let colCount = max(headers.count, rows.map(\.count).max() ?? 0)
        return (0..<colCount).map { colIdx in
            !rows.isEmpty && rows.allSatisfy { row in
                let cell = colIdx < row.count ? row[colIdx] : ""
                return cell.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    || NaraInlineReportContract.isNumericCell(cell)
            }
        }
    }

    private static func measureTextWidth(_ text: String, bold: Bool, monospacedDigits: Bool) -> CGFloat {
        guard !text.isEmpty else { return 0 }
        let size: CGFloat = bold ? AgentFlowTypeSize.xxxs : AgentFlowTypeSize.xxs
        #if canImport(UIKit)
        let font: UIFont = {
            if monospacedDigits {
                return UIFont.monospacedDigitSystemFont(ofSize: size, weight: bold ? .semibold : .regular)
            }
            return UIFont.systemFont(ofSize: size, weight: bold ? .semibold : .regular)
        }()
        return (text as NSString).size(withAttributes: [.font: font]).width
        #elseif canImport(AppKit)
        let font: NSFont = {
            if monospacedDigits {
                return NSFont.monospacedDigitSystemFont(ofSize: size, weight: bold ? .semibold : .regular)
            }
            return NSFont.systemFont(ofSize: size, weight: bold ? .semibold : .regular)
        }()
        return (text as NSString).size(withAttributes: [.font: font]).width
        #else
        return CGFloat(text.count) * size * 0.7
        #endif
    }
}

public struct NaraInlineReportGroupView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let blocks: [GenUiBlock]

    public init(blocks: [GenUiBlock]) {
        self.blocks = blocks
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let visible = deduplicatedVisibleBlocks(blocks)
        if !visible.isEmpty {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2_5) {
                ForEach(visible) { block in
                    sectionCard(for: block, palette: palette)
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("nara-inline-report-group")
        }
    }

    private func deduplicatedVisibleBlocks(_ input: [GenUiBlock]) -> [GenUiBlock] {
        var seen = Set<String>()
        var result: [GenUiBlock] = []
        for block in input where hasRenderableContent(block) {
            if seen.insert(block.id).inserted {
                result.append(block)
            }
            if result.count >= NaraInlineReportContract.maxGroupSections {
                break
            }
        }
        return result
    }

    private func hasRenderableContent(_ block: GenUiBlock) -> Bool {
        if block.presentation == NaraInlineReportContract.presentationV1, block.inlineReport != nil {
            return true
        }
        return !block.columns.isEmpty
            || !block.rows.isEmpty
            || !block.plainTextFallback.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    @ViewBuilder
    private func sectionCard(for block: GenUiBlock, palette: AgentFlowPalette) -> some View {
        let report = block.presentation == NaraInlineReportContract.presentationV1 ? block.inlineReport : nil
        let roleLabel = report?.role.labelKo ?? "표"
        let headerTitle = block.title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? roleLabel : block.title
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2_5) {
            HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                Text(headerTitle)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: AgentFlowSpace.u1)
                Text(roleLabel)
                    .font(AgentFlowFont.xxxs.weight(.medium))
                    .foregroundStyle(palette.fg3)
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .padding(.vertical, AgentFlowSpace.u0_5)
                    .background(Capsule(style: .continuous).fill(palette.s2))
            }

            if let report {
                switch report {
                case .kpi(_, _, let items):
                    kpiGrid(items: items, palette: palette)
                case .comparison(_, _, let unit, _, let items):
                    comparisonBars(items: items, unit: unit, palette: palette)
                case .progress(_, _, _, let items):
                    progressBars(items: items, palette: palette)
                case .table:
                    reportTable(headers: block.columns, rows: block.rows, palette: palette)
                }
                metaFooter(source: report.source, asOf: report.asOf, palette: palette)
            } else {
                fallbackContent(for: block, palette: palette)
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nara-inline-report-section-\(block.id)")
    }

    private func kpiGrid(items: [NaraInlineReportKpiItem], palette: AgentFlowPalette) -> some View {
        let columns = [
            GridItem(.flexible(minimum: AgentFlowSpace.u9), spacing: AgentFlowSpace.u2, alignment: .top),
            GridItem(.flexible(minimum: AgentFlowSpace.u9), spacing: AgentFlowSpace.u2, alignment: .top)
        ]
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        return LazyVGrid(columns: columns, alignment: .leading, spacing: AgentFlowSpace.u2) {
            ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(item.label)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(NaraInlineReportContract.formatValueWithUnit(item.value, unit: item.unit))
                        .font(AgentFlowFont.title.monospacedDigit())
                        .foregroundStyle(palette.fg)
                        .fixedSize(horizontal: false, vertical: true)
                    if let baseline = item.baseline {
                        Text("기준 \(NaraInlineReportContract.formatValueWithUnit(baseline, unit: item.unit))")
                            .font(AgentFlowFont.xxxs.monospacedDigit())
                            .foregroundStyle(palette.fg3)
                    }
                    if let deltaText = kpiDeltaSummary(item) {
                        Text(deltaText)
                            .font(AgentFlowFont.xxxs.weight(.medium).monospacedDigit())
                            .foregroundStyle(palette.fg2)
                    }
                }
                .padding(AgentFlowSpace.u2_5)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(shape.fill(palette.s2))
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("nara-inline-report-kpi-\(index)")
            }
        }
    }

    private func kpiDeltaSummary(_ item: NaraInlineReportKpiItem) -> String? {
        var parts: [String] = []
        if let delta = item.delta {
            parts.append(NaraInlineReportContract.formatSignedDelta(delta, unit: item.unit))
        }
        if let pct = item.deltaPct {
            parts.append("(\(NaraInlineReportContract.formatSignedPct(pct)))")
        }
        return parts.isEmpty ? nil : parts.joined(separator: " ")
    }

    private func comparisonBars(items: [NaraInlineReportComparisonItem], unit: String, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                        Text(item.label)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                            .fixedSize(horizontal: false, vertical: true)
                        Spacer(minLength: AgentFlowSpace.u1)
                        Text(NaraInlineReportContract.formatValueWithUnit(item.value, unit: unit))
                            .font(AgentFlowFont.xxs.weight(.semibold).monospacedDigit())
                            .foregroundStyle(palette.fg)
                    }
                    proportionalBar(barBps: item.barBps, palette: palette)
                }
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("nara-inline-report-comparison-\(index)")
            }
        }
    }

    private func progressBars(items: [NaraInlineReportProgressItem], palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                        Text(item.label)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                            .fixedSize(horizontal: false, vertical: true)
                        Spacer(minLength: AgentFlowSpace.u1)
                        Text(item.display)
                            .font(AgentFlowFont.xxs.weight(.semibold).monospacedDigit())
                            .foregroundStyle(palette.fg)
                    }
                    proportionalBar(barBps: item.barBps, palette: palette)
                }
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("nara-inline-report-progress-\(index)")
            }
        }
    }

    private func proportionalBar(barBps: Int, palette: AgentFlowPalette) -> some View {
        let fraction = CGFloat(NaraInlineReportContract.barFraction(barBps))
        return GeometryReader { proxy in
            ZStack(alignment: .leading) {
                Capsule(style: .continuous)
                    .fill(palette.hov)
                if fraction > 0 {
                    Capsule(style: .continuous)
                        .fill(palette.fg2)
                        .frame(width: max(proxy.size.width * fraction, AgentFlowSpace.u1))
                }
            }
        }
        .frame(height: AgentFlowSpace.u2)
        .frame(maxWidth: .infinity)
    }

    @ViewBuilder
    private func fallbackContent(for block: GenUiBlock, palette: AgentFlowPalette) -> some View {
        if !block.columns.isEmpty || !block.rows.isEmpty {
            reportTable(headers: block.columns, rows: block.rows, palette: palette)
        } else {
            Text(block.plainTextFallback)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func reportTable(headers: [String], rows: [[String]], palette: AgentFlowPalette) -> some View {
        let numericFlags = NaraInlineReportTableLayout.numericColumnFlags(headers: headers, rows: rows)
        let widths = NaraInlineReportTableLayout.columnWidths(
            headers: headers,
            rows: rows,
            numericColumns: numericFlags
        )
        let colCount = widths.count
        let tableShape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)

        return ScrollView(.horizontal, showsIndicators: false) {
            VStack(alignment: .leading, spacing: 0) {
                if !headers.isEmpty {
                    HStack(alignment: .center, spacing: AgentFlowSpace.u3) {
                        ForEach(0..<colCount, id: \.self) { colIdx in
                            let header = colIdx < headers.count ? headers[colIdx] : ""
                            let isNumeric = colIdx < numericFlags.count ? numericFlags[colIdx] : false
                            Text(header)
                                .font(AgentFlowFont.xxxs.weight(.semibold))
                                .foregroundStyle(palette.fg2)
                                .multilineTextAlignment(isNumeric ? .trailing : .leading)
                                .frame(width: widths[colIdx], alignment: isNumeric ? .trailing : .leading)
                                .accessibilityIdentifier("nara-inline-report-col-header-\(colIdx)")
                        }
                    }
                    .padding(.horizontal, AgentFlowSpace.u2_5)
                    .padding(.vertical, AgentFlowSpace.u2)
                    .background(palette.s2)
                    Rectangle()
                        .fill(palette.line)
                        .frame(height: AgentFlowBorder.hairline)
                }
                ForEach(Array(rows.enumerated()), id: \.offset) { rowIdx, row in
                    if rowIdx > 0 {
                        Rectangle()
                            .fill(palette.line)
                            .frame(height: AgentFlowBorder.hairline)
                    }
                    HStack(alignment: .top, spacing: AgentFlowSpace.u3) {
                        ForEach(0..<colCount, id: \.self) { colIdx in
                            let cell = colIdx < row.count ? row[colIdx] : ""
                            let isNumeric = colIdx < numericFlags.count ? numericFlags[colIdx] : false
                            Text(cell)
                                .font(isNumeric ? AgentFlowFont.xxs.monospacedDigit() : AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg)
                                .multilineTextAlignment(isNumeric ? .trailing : .leading)
                                .fixedSize(horizontal: false, vertical: true)
                                .frame(width: widths[colIdx], alignment: isNumeric ? .trailing : .leading)
                                .accessibilityIdentifier("nara-inline-report-cell-\(rowIdx)-\(colIdx)")
                        }
                    }
                    .padding(.horizontal, AgentFlowSpace.u2_5)
                    .padding(.vertical, AgentFlowSpace.u2)
                    .background(rowIdx.isMultiple(of: 2) ? palette.s1 : palette.sunk)
                }
            }
            .clipShape(tableShape)
            .overlay(tableShape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nara-inline-report-table-grid")
    }

    private func metaFooter(source: String, asOf: String?, palette: AgentFlowPalette) -> some View {
        let formattedAsOf = asOf.map { NaraInlineReportContract.formatAsOf($0) }
        let parts = [
            "출처: \(source)",
            formattedAsOf.map { "기준: \($0)" }
        ].compactMap { $0 }
        return Text(parts.joined(separator: " · "))
            .font(AgentFlowFont.xxxs)
            .foregroundStyle(palette.fg4)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier("nara-inline-report-meta")
    }
}
