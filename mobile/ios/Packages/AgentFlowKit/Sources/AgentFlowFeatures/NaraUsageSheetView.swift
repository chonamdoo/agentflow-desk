import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if os(iOS)
import UIKit
#endif

public enum NaraUsageFormatters {
    public static func tokenCount(_ count: Int) -> String {
        let value = max(0, count)
        if value < 10_000 {
            return NumberFormatter.localizedString(from: NSNumber(value: value), number: .decimal)
        }
        let man = Double(value) / 10_000.0
        let formatted: String
        if value < 1_000_000 {
            let rounded = (man * 10).rounded() / 10
            if rounded.truncatingRemainder(dividingBy: 1) == 0 {
                formatted = "\(Int(rounded))"
            } else {
                formatted = String(format: "%.1f", rounded)
            }
        } else {
            formatted = "\(Int(man.rounded()))"
        }
        return "\(formatted)만"
    }

    public static func shortDayLabel(_ raw: String) -> String {
        let pieces = raw.split(separator: "-")
        guard pieces.count == 3, let month = Int(pieces[1]), let day = Int(pieces[2]) else {
            return raw
        }
        return "\(month)월 \(day)일"
    }
}

public enum NaraUsageAccountBreakdown {
    public struct Row: Equatable, Sendable {
        public let label: String
        public let value: String

        public init(label: String, value: String) {
            self.label = label
            self.value = value
        }
    }

    public struct Result: Equatable, Sendable {
        public let totalLabel: String
        public let rows: [Row]
        public let emptyMessage: String?
        public let hasPartialUnpriced: Bool
        public let hasKnownCost: Bool
        public let knownCostTotal: Double
        public let knownCostProviders: Set<String>
        public let unpricedProviders: Set<String>

        public init(
            totalLabel: String,
            rows: [Row],
            emptyMessage: String?,
            hasPartialUnpriced: Bool = false,
            hasKnownCost: Bool = false,
            knownCostTotal: Double = 0.0,
            knownCostProviders: Set<String> = [],
            unpricedProviders: Set<String> = []
        ) {
            self.totalLabel = totalLabel
            self.rows = rows
            self.emptyMessage = emptyMessage
            self.hasPartialUnpriced = hasPartialUnpriced
            self.hasKnownCost = hasKnownCost
            self.knownCostTotal = knownCostTotal
            self.knownCostProviders = knownCostProviders
            self.unpricedProviders = unpricedProviders
        }
    }

    private final class Aggregate {
        let provider: String
        let accountId: String
        let label: String
        var tokens = 0
        var knownCost = 0.0
        var hasKnownCost = false
        var hasUnpriced = false

        init(provider: String, accountId: String, label: String) {
            self.provider = provider
            self.accountId = accountId
            self.label = label
        }
    }

    public static func compute(
        overview: UsageOverview,
        isTokens: Bool,
        selectedProvider: String?,
        sliceLabels: Set<String>,
        hasAllDays: Bool,
        isFullRange: Bool,
        providers: ProviderDirectory = ProviderDirectory()
    ) -> Result {
        let normalizedSelected = selectedProvider?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        func matchesProvider(_ provider: String) -> Bool {
            guard let normalizedSelected, !normalizedSelected.isEmpty else { return true }
            return provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == normalizedSelected
        }

        let summaryNames = Dictionary(
            overview.providerSummaries.map { ($0.provider.lowercased(), $0.displayName) },
            uniquingKeysWith: { first, _ in first }
        )
        let hasMultipleAccounts = Dictionary(
            grouping: overview.providerSummaries.filter { matchesProvider($0.provider) },
            by: { $0.provider.lowercased() }
        ).values.contains(where: { Set($0.map(\.accountId)).count > 1 })

        guard overview.dailyByAccount != nil || overview.byAccount != nil else {
            return Result(
                totalLabel: "",
                rows: [],
                emptyMessage: hasMultipleAccounts ? "계정별 집계 정보가 없어요." : nil
            )
        }

        var order: [String] = []
        var aggregates: [String: Aggregate] = [:]

        func record(provider: String, accountId: String, rawLabel: String, totals: UsageTokenTotalsSummary) {
            let cleanProvider = provider.trimmingCharacters(in: .whitespacesAndNewlines)
            let cleanAccountId = accountId.trimmingCharacters(in: .whitespacesAndNewlines)
            let key = "\(cleanProvider.lowercased()):\(cleanAccountId)"
            let agg: Aggregate
            if let existing = aggregates[key] {
                agg = existing
            } else {
                let accountLabel = resolvedAccountLabel(accountId: cleanAccountId, rawLabel: rawLabel)
                let display: String
                if let normalizedSelected, !normalizedSelected.isEmpty {
                    display = accountLabel
                } else {
                    let providerName = summaryNames[cleanProvider.lowercased()]
                        ?? providers.entry(cleanProvider)?.displayName
                        ?? cleanProvider
                    display = providerName.isEmpty ? accountLabel : "\(providerName) · \(accountLabel)"
                }
                agg = Aggregate(provider: cleanProvider, accountId: cleanAccountId, label: display)
                aggregates[key] = agg
                order.append(key)
            }
            agg.tokens += max(0, totals.totalTokens)
            let status = totals.costStatus.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let unpriced = status == "unknown" || status == "partial" || totals.unpricedTurns > 0
            if let resolved = totals.resolvedCostUsd, resolved.isFinite {
                agg.knownCost += resolved
                agg.hasKnownCost = true
                if unpriced {
                    agg.hasUnpriced = true
                }
            } else if unpriced {
                if let rawCost = totals.costUsd, rawCost.isFinite, (rawCost > 0 || (status != "unknown" && totals.turns > totals.unpricedTurns)) {
                    agg.knownCost += rawCost
                    agg.hasKnownCost = true
                }
                agg.hasUnpriced = true
            } else if let rawCost = totals.costUsd, rawCost.isFinite, (totals.turns > 0 || rawCost > 0) {
                agg.knownCost += rawCost
                agg.hasKnownCost = true
            } else if totals.turns > 0 {
                agg.hasUnpriced = true
            }
        }

        let hasDailyRows = overview.dailyByAccount.map { !$0.isEmpty } ?? false
        if let dailyRows = overview.dailyByAccount, hasDailyRows {
            for row in dailyRows where matchesProvider(row.provider) && (!hasAllDays || sliceLabels.contains(row.date)) {
                record(provider: row.provider, accountId: row.accountId, rawLabel: row.label, totals: row.totals)
            }
        } else if let summaryBuckets = overview.byAccount, !summaryBuckets.isEmpty, isFullRange {
            for bucket in summaryBuckets where matchesProvider(bucket.provider) {
                record(provider: bucket.provider, accountId: bucket.accountId, rawLabel: bucket.label, totals: bucket.totals)
            }
        }

        if order.isEmpty {
            let hasSummaryFallback = !(overview.byAccount?.isEmpty ?? true)
            let message: String?
            if !hasDailyRows && !isFullRange && hasSummaryFallback {
                message = "이 기간의 계정별 집계 정보가 없어요."
            } else if hasMultipleAccounts {
                message = "이 기간의 계정별 사용 기록이 없어요."
            } else {
                message = nil
            }
            return Result(totalLabel: "", rows: [], emptyMessage: message)
        }

        let entries = order.compactMap { aggregates[$0] }
        let rows: [Row] = entries.map { entry in
            let valueText: String
            if isTokens {
                valueText = NaraUsageFormatters.tokenCount(entry.tokens)
            } else if entry.hasKnownCost && entry.hasUnpriced {
                valueText = "\(UsageFormat.usd(entry.knownCost)) (일부)"
            } else if entry.hasKnownCost {
                valueText = UsageFormat.usd(entry.knownCost)
            } else if entry.hasUnpriced {
                valueText = "가격 모름"
            } else {
                valueText = "기록 없음"
            }
            return Row(label: entry.label, value: valueText)
        }

        let anyKnown = entries.contains(where: \.hasKnownCost)
        let anyUnpriced = entries.contains(where: \.hasUnpriced)
        let hasPartialUnpriced = !isTokens && anyKnown && anyUnpriced
        let totalLabel: String
        if isTokens {
            totalLabel = NaraUsageFormatters.tokenCount(entries.reduce(0) { $0 + $1.tokens })
        } else if hasPartialUnpriced {
            totalLabel = "확인된 비용 \(UsageFormat.usd(entries.reduce(0.0) { $0 + $1.knownCost }))"
        } else if anyKnown {
            totalLabel = UsageFormat.usd(entries.reduce(0.0) { $0 + $1.knownCost })
        } else if anyUnpriced {
            totalLabel = "가격을 몰라요"
        } else {
            totalLabel = "기록 없음"
        }

        let knownCostTotal = entries.filter(\.hasKnownCost).reduce(0.0) { $0 + $1.knownCost }
        let knownCostProviders = Set(entries.filter(\.hasKnownCost).map { $0.provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() })
        let unpricedProviders = Set(entries.filter(\.hasUnpriced).map { $0.provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() })

        return Result(
            totalLabel: totalLabel,
            rows: rows,
            emptyMessage: nil,
            hasPartialUnpriced: hasPartialUnpriced,
            hasKnownCost: anyKnown,
            knownCostTotal: knownCostTotal,
            knownCostProviders: knownCostProviders,
            unpricedProviders: unpricedProviders
        )
    }

    private static func resolvedAccountLabel(accountId: String, rawLabel: String) -> String {
        let trimmedLabel = rawLabel.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmedLabel.isEmpty && trimmedLabel != accountId {
            return isDefaultAccountToken(trimmedLabel) ? "내 계정" : trimmedLabel
        }
        return isDefaultAccountToken(accountId) || accountId.isEmpty ? "내 계정" : accountId
    }

    private static func isDefaultAccountToken(_ value: String) -> Bool {
        let lower = value.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return lower == "default" || lower.hasPrefix("default:") || lower.hasPrefix("host:")
    }
}

public struct NaraUsageSliceCostState: Equatable, Sendable {
    public let hasUnpricedActivity: Bool
    public let hasKnownCost: Bool
    public let isPartial: Bool
    public let isUnpriced: Bool
}

public enum NaraUsageMetricsNotice {
    public static func sliceCostState(
        isTokens: Bool,
        hasUnpricedActivity: Bool,
        hasKnownCost: Bool
    ) -> NaraUsageSliceCostState {
        let activeUnpriced = !isTokens && hasUnpricedActivity
        return NaraUsageSliceCostState(
            hasUnpricedActivity: activeUnpriced,
            hasKnownCost: hasKnownCost,
            isPartial: activeUnpriced && hasKnownCost,
            isUnpriced: activeUnpriced && !hasKnownCost
        )
    }

    public static func resolvedFallbackCost(
        overview: UsageOverview,
        accountResult: NaraUsageAccountBreakdown.Result
    ) -> Double {
        if let resolved = overview.resolvedCostUsd {
            return resolved
        }
        if accountResult.hasKnownCost {
            return accountResult.knownCostTotal
        }
        return overview.totalCostUsd
    }

    public static func evaluateFallbackCostState(
        overview: UsageOverview,
        isTokens: Bool,
        accountResult: NaraUsageAccountBreakdown.Result
    ) -> NaraUsageSliceCostState {
        let overviewStatus = overview.costStatus?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        let overviewHasUnpriced = overviewStatus == "unknown"
            || overviewStatus == "partial"
            || overview.unpricedTurnCount > 0
        let fallbackCost = resolvedFallbackCost(overview: overview, accountResult: accountResult)
        let fallbackHasKnownCost = overview.resolvedCostUsd != nil
            || fallbackCost > 0
            || accountResult.hasKnownCost
            || overviewStatus == "partial"
        return sliceCostState(
            isTokens: isTokens,
            hasUnpricedActivity: overviewHasUnpriced || !accountResult.unpricedProviders.isEmpty,
            hasKnownCost: fallbackHasKnownCost
        )
    }

    static func periodFallback(
        overview: UsageOverview,
        labels: [String],
        accountResult: NaraUsageAccountBreakdown.Result,
        isTokens: Bool
    ) -> (cost: Double, state: NaraUsageSliceCostState) {
        if labels.count == overview.fullDailyLabels.count {
            return (
                resolvedFallbackCost(overview: overview, accountResult: accountResult),
                evaluateFallbackCostState(overview: overview, isTokens: isTokens, accountResult: accountResult)
            )
        }
        var known = accountResult.hasKnownCost
        var cost = accountResult.knownCostTotal
        var unpriced = !accountResult.unpricedProviders.isEmpty
        for label in labels {
            guard let day = overview.dailyTotals[label] else {
                if !accountResult.hasKnownCost { unpriced = true }
                continue
            }
            let status = day.costStatus.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            if status == "unknown" || status == "partial" || day.unpricedTurns > 0 ||
                (day.resolvedCostUsd == nil && day.costUsd == nil && (day.turns > 0 || day.totalTokens > 0)) {
                unpriced = true
            }
            guard !accountResult.hasKnownCost else { continue }
            if let resolved = day.resolvedCostUsd {
                known = true
                cost += resolved
            } else if status == "partial" || (day.costUsd ?? 0) > 0 ||
                (day.costUsd != nil && status != "unknown" && (day.unpricedTurns == 0 || day.turns > day.unpricedTurns)) {
                known = true
                cost += day.costUsd ?? 0
            }
        }
        return (cost, sliceCostState(isTokens: isTokens, hasUnpricedActivity: unpriced, hasKnownCost: known))
    }

    public static func evaluateSeriesSliceCostState(
        overview: UsageOverview,
        matchingSeries: [UsageSeriesBreakdown],
        seriesSummaries: [String: NaraUsageSeriesSliceSummary],
        indices: [Int],
        isTokens: Bool,
        accountResult: NaraUsageAccountBreakdown.Result
    ) -> NaraUsageSliceCostState {
        let overviewStatus = overview.costStatus?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        let overviewHasUnpriced = overviewStatus == "unknown"
            || overviewStatus == "partial"
            || overview.unpricedTurnCount > 0
        let sliceTotal: Double = {
            if indices.isEmpty { return 0 }
            if matchingSeries.isEmpty {
                return indices.reduce(0.0) { partial, index in
                    partial + (index < overview.fullDailyUsd.count ? overview.fullDailyUsd[index] : 0)
                }
            }
            return matchingSeries.reduce(0.0) { partial, series in
                partial + (seriesSummaries[series.id]?.costUsd ?? 0)
            }
        }()
        let sliceTokens = indices.reduce(0) { partial, index in
            partial + (index < overview.fullDailyTokens.count ? overview.fullDailyTokens[index] : 0)
        }
        let accountHasUnpriced = !accountResult.unpricedProviders.isEmpty
        let hasUnpriced = matchingSeries.isEmpty
            ? ((overviewHasUnpriced && (sliceTotal > 0 || sliceTokens > 0)) || accountHasUnpriced)
            : (accountHasUnpriced || matchingSeries.contains { series in
                guard let summary = seriesSummaries[series.id] else { return false }
                return summary.isUnpriced || summary.isPartial
            })
        let hasKnownCost = matchingSeries.isEmpty
            ? (sliceTotal > 0 || accountResult.hasKnownCost)
            : (accountResult.hasKnownCost || matchingSeries.contains { seriesSummaries[$0.id]?.hasKnownCost == true })
        return sliceCostState(
            isTokens: isTokens,
            hasUnpricedActivity: hasUnpriced,
            hasKnownCost: hasKnownCost
        )
    }

    public static func shouldShowEmptyNote(
        matchingSeriesEmpty: Bool,
        hasSelectedProvider: Bool,
        accountRowsEmpty: Bool
    ) -> Bool {
        matchingSeriesEmpty && hasSelectedProvider && accountRowsEmpty
    }

    public static func shouldShowPartialHint(
        isTokens: Bool,
        bodyHasPartial: Bool,
        accountHasPartial: Bool
    ) -> Bool {
        !isTokens && (bodyHasPartial || accountHasPartial)
    }
}

public struct NaraUsageSheetView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraIsCompactLandscape) private var isCompactLandscape
    private let store: UsageStore
    private let connection: ConnectionStore?
    private let isOnline: Bool
    private let hostLinkPhase: HostLinkState.Phase
    private let hostLinkName: String?
    private let hostLinkLastConfirmedAt: Date?
    private let onOpenBudgetSettings: (() -> Void)?
    private let onPair: (() -> Void)?
    private let onReconnect: (() -> Void)?
    private let onRetryConnection: (() -> Void)?
    private let onClose: () -> Void

    @State private var selectedTab: NaraUsageTab = .limits
    @State private var selectedGroupMode: NaraUsageGroupMode = .byProvider
    @State private var selectedRange: NaraUsageRange = .week
    @State private var selectedHostId: String?
    @State private var selectedProvider: String?
    @State private var isFilterExpanded = false

    public init(
        store: UsageStore,
        connection: ConnectionStore? = nil,
        isOnline: Bool = true,
        hostLinkPhase: HostLinkState.Phase = .connected,
        hostLinkName: String? = nil,
        hostLinkLastConfirmedAt: Date? = nil,
        onOpenBudgetSettings: (() -> Void)? = nil,
        onPair: (() -> Void)? = nil,
        onReconnect: (() -> Void)? = nil,
        onRetryConnection: (() -> Void)? = nil,
        onClose: @escaping () -> Void
    ) {
        self.store = store
        self.connection = connection
        self.isOnline = isOnline
        self.hostLinkPhase = hostLinkPhase
        self.hostLinkName = hostLinkName
        self.hostLinkLastConfirmedAt = hostLinkLastConfirmedAt
        self.onOpenBudgetSettings = onOpenBudgetSettings
        self.onPair = onPair
        self.onReconnect = onReconnect
        self.onRetryConnection = onRetryConnection
        self.onClose = onClose
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let hostOptions = resolvedHostOptions()
        let providerOptions = resolvedProviderOptions()
        let hasActiveFilter = selectedHostId != nil || selectedProvider != nil

        VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: isCompactLandscape ? AgentFlowSpace.u1 : AgentFlowSpace.u2) {
                if isCompactLandscape {
                    compactLandscapeHeader(
                        palette: palette,
                        hasActiveFilter: hasActiveFilter,
                        hostOptions: hostOptions,
                        providerOptions: providerOptions
                    )
                } else {
                    header(
                        palette: palette,
                        hasActiveFilter: hasActiveFilter,
                        hostOptions: hostOptions,
                        providerOptions: providerOptions
                    )
                    NaraUsageTabs(selection: $selectedTab, compact: false)
                        .frame(maxWidth: .infinity)
                        .padding(.horizontal, AgentFlowSpace.u3)
                }
                if isFilterExpanded {
                    NaraUsageFilterChips(
                        hostOptions: hostOptions,
                        providerOptions: providerOptions,
                        selectedHostId: $selectedHostId,
                        selectedProvider: $selectedProvider
                    )
                    .padding(.horizontal, AgentFlowSpace.u3)
                }
            }
            .padding(.top, AgentFlowSpace.u1)
            .padding(.bottom, AgentFlowSpace.u1)
            .frame(maxWidth: isCompactLandscape ? 720 : .infinity, alignment: .leading)
            .background(palette.bg)

            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    NaraUsageContentView(
                        store: store,
                        connection: connection,
                        isOnline: isOnline,
                        hostLinkPhase: hostLinkPhase,
                        hostLinkName: hostLinkName,
                        hostLinkLastConfirmedAt: hostLinkLastConfirmedAt,
                        selectedTab: $selectedTab,
                        selectedGroupMode: $selectedGroupMode,
                        selectedRange: $selectedRange,
                        selectedHostId: $selectedHostId,
                        selectedProvider: $selectedProvider,
                        showsEmbeddedTabBar: false,
                        hasShellConnectionBanner: false,
                        onPair: onPair,
                        onReconnect: onReconnect,
                        onRetryConnection: onRetryConnection
                    )
                    if let onOpenBudgetSettings {
                        Button(action: onOpenBudgetSettings) {
                            HStack(spacing: AgentFlowSpace.u3) {
                                Image(systemName: "slider.horizontal.3")
                                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                                    .foregroundStyle(palette.fg2)
                                    .frame(width: AgentFlowComponentSize.iconLg, height: AgentFlowComponentSize.iconLg)
                                Text("한도와 경고 · 예산 관리")
                                    .font(AgentFlowFont.ui.weight(.medium))
                                    .foregroundStyle(palette.fg)
                                Spacer(minLength: AgentFlowSpace.u1)
                                Image(systemName: "chevron.right")
                                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                                    .foregroundStyle(palette.fg4)
                            }
                            .padding(.horizontal, AgentFlowSpace.u3)
                            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
                            .background(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                                    .fill(palette.lift)
                            )
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("nara-usage-open-budget-settings")
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u1)
                .padding(.bottom, AgentFlowSpace.u6)
                .frame(maxWidth: isCompactLandscape ? 720 : .infinity, alignment: .leading)
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("nara-usage-sheet")
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(palette.bg.ignoresSafeArea())
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar)
        #endif
        .onDisappear {
            isFilterExpanded = false
        }
    }

    @ViewBuilder
    private func compactLandscapeHeader(
        palette: AgentFlowPalette,
        hasActiveFilter: Bool,
        hostOptions: [NaraUsageFilterOption],
        providerOptions: [NaraUsageFilterOption]
    ) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            Button(action: onClose) {
                Image(systemName: "chevron.backward")
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                    .foregroundStyle(palette.fg)
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .keyboardShortcut(.cancelAction)
            .accessibilityLabel("뒤로")
            .accessibilityIdentifier("nara-usage-back")
            Text("사용량")
                .font(AgentFlowFont.title.weight(.semibold))
                .foregroundStyle(palette.fg)
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)
                .accessibilityAddTraits(.isHeader)
            NaraUsageTabs(selection: $selectedTab, compact: true)
                .frame(maxWidth: .infinity)
            filterButton(
                palette: palette,
                hasActiveFilter: hasActiveFilter,
                hostOptions: hostOptions,
                providerOptions: providerOptions
            )
        }
        .padding(.horizontal, AgentFlowSpace.u2)
        .frame(minHeight: AgentFlowLayout.phoneHeaderHeight)
    }

    @ViewBuilder
    private func header(
        palette: AgentFlowPalette,
        hasActiveFilter: Bool,
        hostOptions: [NaraUsageFilterOption],
        providerOptions: [NaraUsageFilterOption]
    ) -> some View {
        HStack(spacing: AgentFlowSpace.u1) {
            Button(action: onClose) {
                Image(systemName: "chevron.backward")
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                    .foregroundStyle(palette.fg)
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .keyboardShortcut(.cancelAction)
            .accessibilityLabel("뒤로")
            .accessibilityIdentifier("nara-usage-back")
            Text("사용량")
                .font(AgentFlowFont.title.weight(.semibold))
                .foregroundStyle(palette.fg)
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityAddTraits(.isHeader)
            filterButton(
                palette: palette,
                hasActiveFilter: hasActiveFilter,
                hostOptions: hostOptions,
                providerOptions: providerOptions
            )
        }
        .padding(.horizontal, AgentFlowSpace.u2)
        .frame(minHeight: AgentFlowLayout.phoneHeaderHeight)
    }

    private func filterButton(
        palette: AgentFlowPalette,
        hasActiveFilter: Bool,
        hostOptions: [NaraUsageFilterOption],
        providerOptions: [NaraUsageFilterOption]
    ) -> some View {
        Button {
            isFilterExpanded.toggle()
        } label: {
            ZStack(alignment: .topTrailing) {
                Image(systemName: "line.3.horizontal.decrease")
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                    .foregroundStyle(isFilterExpanded ? palette.fg : palette.fg3)
                    .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                if hasActiveFilter {
                    Circle()
                        .fill(palette.fg)
                        .frame(width: 6, height: 6)
                        .offset(x: -9, y: 9)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(filterAccessibilityLabel(hostOptions: hostOptions, providerOptions: providerOptions))
        .accessibilityValue(isFilterExpanded ? "펼쳐짐" : "접힘")
        .accessibilityIdentifier("nara-usage-filter-toggle")
    }

    private func filterAccessibilityLabel(
        hostOptions: [NaraUsageFilterOption],
        providerOptions: [NaraUsageFilterOption]
    ) -> String {
        var activeNames: [String] = []
        if let selectedHostId {
            let name = hostOptions.first(where: { $0.id == selectedHostId })?.label ?? selectedHostId
            activeNames.append(name)
        }
        if let selectedProvider {
            let name = providerOptions.first(where: { $0.id == selectedProvider })?.label ?? selectedProvider
            activeNames.append(name)
        }
        if activeNames.isEmpty {
            return "거르기"
        }
        return "거르기, \(activeNames.joined(separator: ", ")) 적용 중"
    }

    private func resolvedHostOptions() -> [NaraUsageFilterOption] {
        guard let active = connection?.state.activeProfile else {
            return []
        }
        return [NaraUsageFilterOption(id: active.id, label: active.label)]
    }

    private func resolvedProviderOptions() -> [NaraUsageFilterOption] {
        guard let overview = store.state.overview else { return [] }
        let groups = NaraUsageGrouping.group(
            windows: overview.limits,
            summaries: overview.providerSummaries
        )
        var options: [NaraUsageFilterOption] = groups.map {
            NaraUsageFilterOption(id: $0.provider, label: $0.displayName)
        }
        var seen = Set(options.map(\.id))
        for series in overview.providerSeries {
            let key = series.key.lowercased()
            if !seen.contains(key) {
                seen.insert(key)
                options.append(NaraUsageFilterOption(id: key, label: series.label))
            }
        }
        return options
    }
}

public struct NaraUsageContentView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.providerDirectory) private var providers
    private let store: UsageStore
    private let connection: ConnectionStore?
    private let isOnline: Bool
    private let hostLinkPhase: HostLinkState.Phase
    private let hostLinkName: String?
    private let hostLinkLastConfirmedAt: Date?
    @Binding private var selectedTab: NaraUsageTab
    @Binding private var selectedGroupMode: NaraUsageGroupMode
    @Binding private var selectedRange: NaraUsageRange
    @Binding private var selectedHostId: String?
    @Binding private var selectedProvider: String?
    private let showsEmbeddedTabBar: Bool
    private let hasShellConnectionBanner: Bool
    private let onPair: (() -> Void)?
    private let onReconnect: (() -> Void)?
    private let onRetryConnection: (() -> Void)?

    @State private var expandedAccountIds: Set<String> = []
    @State private var cooldownUntil: Date?

    public init(
        store: UsageStore,
        connection: ConnectionStore? = nil,
        isOnline: Bool = true,
        hostLinkPhase: HostLinkState.Phase = .connected,
        hostLinkName: String? = nil,
        hostLinkLastConfirmedAt: Date? = nil,
        selectedTab: Binding<NaraUsageTab>,
        selectedGroupMode: Binding<NaraUsageGroupMode> = .constant(.byProvider),
        selectedRange: Binding<NaraUsageRange>,
        selectedHostId: Binding<String?>,
        selectedProvider: Binding<String?>,
        showsEmbeddedTabBar: Bool = true,
        hasShellConnectionBanner: Bool = false,
        onPair: (() -> Void)? = nil,
        onReconnect: (() -> Void)? = nil,
        onRetryConnection: (() -> Void)? = nil
    ) {
        self.store = store
        self.connection = connection
        self.isOnline = isOnline
        self.hostLinkPhase = hostLinkPhase
        self.hostLinkName = hostLinkName
        self.hostLinkLastConfirmedAt = hostLinkLastConfirmedAt
        self._selectedTab = selectedTab
        self._selectedGroupMode = selectedGroupMode
        self._selectedRange = selectedRange
        self._selectedHostId = selectedHostId
        self._selectedProvider = selectedProvider
        self.showsEmbeddedTabBar = showsEmbeddedTabBar
        self.hasShellConnectionBanner = hasShellConnectionBanner
        self.onPair = onPair
        self.onReconnect = onReconnect
        self.onRetryConnection = onRetryConnection
    }

    public var body: some View {
        let state = store.state
        let activeHostId = connection?.state.activeProfile?.id
        let activeHostLabel = connection?.state.activeProfile?.label
        let hostMatchesFilter = selectedHostId == nil || selectedHostId == activeHostId
        let isUnpaired = connection != nil && connection?.state.activeProfile == nil
        let requiresRepair = !isUnpaired && connection?.state.requiresRepair == true
        let isHostLinkDisconnected = hostLinkPhase != .connected
        let isConnectionBlocked = !isOnline || isHostLinkDisconnected
        let canRefresh = !isConnectionBlocked && !hasShellConnectionBanner && !isUnpaired && !requiresRepair && !state.isLoading

        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            if showsEmbeddedTabBar {
                NaraUsageTabs(selection: $selectedTab)
            }
            if isUnpaired {
                NaraNote(
                    message: "연결된 Nara가 없습니다",
                    reason: "기기를 연결하면 사용량을 볼 수 있어요.",
                    tone: .neutral,
                    actionTitle: onPair != nil ? "기기 연결" : nil,
                    actionIdentifier: "nara-usage-pair-button",
                    onAction: onPair
                )
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("nara-usage-unpaired-note")
            } else if !hasShellConnectionBanner {
                if requiresRepair {
                    NaraNote(
                        message: NaraCopy.connectionExpired,
                        tone: .failed,
                        actionTitle: onReconnect != nil ? NaraCopy.reconnect : nil,
                        actionIdentifier: "nara-usage-reconnect-button",
                        onAction: onReconnect
                    )
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("nara-usage-connection-expired")
                } else if !isOnline {
                    let hasCachedOverview = state.overview != nil
                    let retryAction: () -> Void = {
                        onRetryConnection?()
                        store.send(.load)
                    }
                    NaraNote(
                        message: hasCachedOverview
                            ? "연결이 끊겨서 마지막으로 받은 값을 보여 줘요."
                            : "연결이 끊겨서 사용량을 불러오지 못했어요.",
                        reason: hasCachedOverview
                            ? "연결되면 다시 잴 수 있어요."
                            : "연결을 확인한 뒤 다시 시도해 주세요.",
                        tone: .offline,
                        actionTitle: NaraCopy.retryAction,
                        actionIdentifier: "usage-retry-button",
                        onAction: retryAction
                    )
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("nara-usage-offline-note")
                } else if isHostLinkDisconnected {
                    let resolvedHostName = hostLinkName?.trimmingCharacters(in: .whitespacesAndNewlines)
                    let displayHost = (resolvedHostName?.isEmpty == false ? resolvedHostName! : nil)
                        ?? (activeHostLabel?.isEmpty == false ? activeHostLabel! : "컴퓨터")
                    HostLinkLine(
                        hostName: displayHost,
                        phase: hostLinkPhase,
                        lastConfirmedAt: hostLinkLastConfirmedAt,
                        onRetry: { onRetryConnection?() }
                    )
                }
            }
            if state.overview == nil, state.isLoading, !isUnpaired {
                ProgressView()
                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg * 2)
            } else if state.overview == nil, let error = state.errorMessage {
                if !isUnpaired && !requiresRepair && !isConnectionBlocked && !hasShellConnectionBanner {
                    NaraNote(
                        message: "사용량을 불러오지 못했어요",
                        reason: error,
                        tone: .failed,
                        actionTitle: NaraCopy.retryAction,
                        actionIdentifier: "usage-retry-button",
                        onAction: { store.send(.load) }
                    )
                }
            } else if let overview = state.overview, !isUnpaired {
                let showRefreshError = state.errorMessage != nil && !requiresRepair && !isConnectionBlocked && !hasShellConnectionBanner
                NaraUsageGroupModeBar(
                    selection: $selectedGroupMode,
                    isRefreshing: state.isLoading,
                    canRefresh: canRefresh,
                    onRefresh: { store.send(.load) }
                )
                switch selectedTab {
                case .limits:
                    limitsContent(
                        overview: overview,
                        hostLabel: activeHostLabel,
                        hostMatchesFilter: hostMatchesFilter,
                        hasRefreshError: showRefreshError
                    )
                case .cost:
                    metricsContent(
                        overview: overview,
                        isTokens: false,
                        hostLabel: activeHostLabel,
                        hostMatchesFilter: hostMatchesFilter,
                        hasRefreshError: showRefreshError
                    )
                case .tokens:
                    metricsContent(
                        overview: overview,
                        isTokens: true,
                        hostLabel: activeHostLabel,
                        hostMatchesFilter: hostMatchesFilter,
                        hasRefreshError: showRefreshError
                    )
                }
                refreshRow(overview: overview, isLoading: state.isLoading, canRefresh: canRefresh)
            } else if !isUnpaired && !requiresRepair && !isConnectionBlocked && !hasShellConnectionBanner {
                NaraNote(
                    message: "아직 확인된 사용량이 없어요",
                    reason: "연결된 컴퓨터에서 사용량 정보를 받으면 여기에 보여 줘요.",
                    tone: .neutral
                )
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onChange(of: selectedProvider) { _, _ in
            cooldownUntil = nil
        }
        .onChange(of: selectedHostId) { _, _ in
            cooldownUntil = nil
        }
    }

    @ViewBuilder
    private func limitsContent(
        overview: UsageOverview,
        hostLabel: String?,
        hostMatchesFilter: Bool,
        hasRefreshError: Bool
    ) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        TimelineView(.periodic(from: .now, by: 60)) { context in
            let now = context.date
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if !hostMatchesFilter {
                    NaraNote(
                        message: "이 컴퓨터에는 한도를 볼 계정이 없어요.",
                        tone: .neutral
                    )
                } else {
                    let allGroups = NaraUsageGrouping.group(
                        windows: overview.limits,
                        summaries: overview.providerSummaries,
                        hostLabel: hostLabel
                    )
                    let groups = allGroups.filter { group in
                        selectedProvider == nil || selectedProvider == group.provider
                    }
                    let hasAnyPaceTick = groups.contains { group in
                        group.accounts.contains { account in
                            account.windows.contains { window in
                                window.remainingPercent != nil &&
                                    NaraUsagePaceMath.timeRemainingFraction(
                                        resetsAt: window.resetsAt,
                                        windowMinutes: window.windowMinutes,
                                        now: now
                                    ) != nil
                            }
                        }
                    }
                    let staleHostNames = resolvedStaleHostNames(
                        groups: groups,
                        hostLabel: hostLabel,
                        hasRefreshError: hasRefreshError
                    )

                    if groups.isEmpty {
                        NaraNote(
                            message: "아직 확인된 한도 정보가 없어요.",
                            reason: "관측된 프로바이더 한도가 없어요.",
                            tone: .neutral
                        )
                    } else if selectedGroupMode == .byAccount {
                        let flatAccounts: [(provider: String, displayName: String, account: NaraUsageAccountGroup)] = groups.flatMap { group in
                            group.accounts.map { account in
                                (provider: group.provider, displayName: group.displayName, account: account)
                            }
                        }
                        if flatAccounts.isEmpty {
                            ForEach(groups) { group in
                                providerCard(
                                    group: group,
                                    warnRemainingPercent: overview.warnRemainingPercent,
                                    hostLabel: hostLabel,
                                    now: now,
                                    palette: palette
                                )
                            }
                        } else {
                            ForEach(flatAccounts, id: \.account.id) { item in
                                accountModeCard(
                                    providerId: item.provider,
                                    providerName: item.displayName,
                                    account: item.account,
                                    warnRemainingPercent: overview.warnRemainingPercent,
                                    now: now,
                                    palette: palette
                                )
                            }
                        }
                    } else {
                        ForEach(groups) { group in
                            providerCard(
                                group: group,
                                warnRemainingPercent: overview.warnRemainingPercent,
                                hostLabel: hostLabel,
                                now: now,
                                palette: palette
                            )
                        }
                    }

                    if hasAnyPaceTick {
                        Text("세로 눈금은 초기화까지 남은 시간이에요. 막대가 눈금보다 길면 여유가 있어요.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }

                    if !hasShellConnectionBanner,
                       let staleMessage = NaraUsageStaleCopy.bannerMessage(
                           failedHostNames: staleHostNames,
                           isOffline: !isOnline || hostLinkPhase != .connected
                       ) {
                        NaraUsageStaleBanner(message: staleMessage)
                    }
                }
            }
        }
    }

    private func accountModeCard(
        providerId: String,
        providerName: String,
        account: NaraUsageAccountGroup,
        warnRemainingPercent: Int,
        now: Date,
        palette: AgentFlowPalette
    ) -> some View {
        NaraUsageAccountCard(
            providerId: providerId,
            providerName: providerName,
            accountLabel: account.accountLabel
        ) {
            if account.billingInactive {
                billingInactiveBadge(palette: palette)
            } else if account.windows.isEmpty {
                Text(verbatim: NaraUsageGrouping.unavailableCopy(for: account.unavailableReason))
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            } else {
                accountWindowsStack(
                    windows: account.windows,
                    warnRemainingPercent: warnRemainingPercent,
                    now: now
                )
            }
        }
        .accessibilityIdentifier("nara-usage-account-card-\(account.id)")
    }

    private func providerCard(
        group: NaraUsageProviderGroup,
        warnRemainingPercent: Int,
        hostLabel: String?,
        now: Date,
        palette: AgentFlowPalette
    ) -> some View {
        NaraUsageProviderCard(providerId: group.provider, providerName: group.displayName) {
            if group.accounts.isEmpty {
                Text(verbatim: NaraUsageGrouping.unavailableCopy(for: group.unavailableReason))
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            } else {
                if let primary = group.primaryAccount {
                    accountHeaderLine(account: primary, hostLabel: hostLabel, now: now, palette: palette)
                    if primary.billingInactive {
                        billingInactiveBadge(palette: palette)
                    } else if primary.windows.isEmpty {
                        Text(verbatim: NaraUsageGrouping.unavailableCopy(for: primary.unavailableReason))
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    } else {
                        accountWindowsStack(
                            windows: primary.windows,
                            warnRemainingPercent: warnRemainingPercent,
                            now: now
                        )
                    }
                }
                ForEach(group.additionalAccounts) { account in
                    if account.billingInactive {
                        HStack(spacing: AgentFlowSpace.u2) {
                            Text(verbatim: account.accountLabel)
                                .font(AgentFlowFont.ui.weight(.medium))
                                .foregroundStyle(palette.fg)
                            Spacer(minLength: AgentFlowSpace.u1)
                            billingInactiveBadge(palette: palette)
                        }
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                    } else {
                        let isExpanded = expandedAccountIds.contains(account.id)
                        NaraUsageAccountAccordionRow(
                            account: account,
                            warnRemainingPercent: warnRemainingPercent,
                            isExpanded: isExpanded
                        ) {
                            if isExpanded {
                                expandedAccountIds.remove(account.id)
                            } else {
                                expandedAccountIds.insert(account.id)
                            }
                        }
                        if isExpanded {
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                                if let measured = account.latestMeasuredAt.flatMap({
                                    UsageView.limitMeasuredLabel($0, isStale: false, now: now)
                                }) {
                                    Text(verbatim: measured)
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg3)
                                }
                                if account.windows.isEmpty {
                                    Text(verbatim: NaraUsageGrouping.unavailableCopy(for: account.unavailableReason))
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg3)
                                } else {
                                    accountWindowsStack(
                                        windows: account.windows,
                                        warnRemainingPercent: warnRemainingPercent,
                                        now: now
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    private func accountHeaderLine(
        account: NaraUsageAccountGroup,
        hostLabel: String?,
        now: Date,
        palette: AgentFlowPalette
    ) -> some View {
        let measured = account.latestMeasuredAt.flatMap {
            UsageView.limitMeasuredLabel($0, isStale: false, now: now)
        }
        let subtitleParts = [
            account.accountLabel,
            hostLabel,
            measured
        ].compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        return Text(verbatim: subtitleParts.joined(separator: " · "))
            .font(AgentFlowFont.xxs)
            .foregroundStyle(palette.fg3)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func billingInactiveBadge(palette: AgentFlowPalette) -> some View {
        Text("결제 중단")
            .font(AgentFlowFont.xxxs.weight(.medium))
            .foregroundStyle(palette.fg2)
            .padding(.horizontal, AgentFlowSpace.u2)
            .padding(.vertical, AgentFlowSpace.u1)
            .background(Capsule(style: .continuous).fill(palette.hov))
    }

    private func accountWindowsStack(
        windows: [UsageLimitWindow],
        warnRemainingPercent: Int,
        now: Date
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
            ForEach(windows) { window in
                NaraUsageLimitRow(
                    window: window,
                    warnRemainingPercent: warnRemainingPercent,
                    now: now
                )
            }
        }
    }

    @ViewBuilder
    private func metricsContent(
        overview: UsageOverview,
        isTokens: Bool,
        hostLabel: String?,
        hostMatchesFilter: Bool,
        hasRefreshError: Bool
    ) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraUsageRangeTabs(selection: $selectedRange)
        if !hostMatchesFilter {
            NaraNote(
                message: "여기에는 아직 사용 기록이 없어요.",
                tone: .neutral
            )
        } else {
            let matchingSeries = overview.providerSeries.filter { series in
                selectedProvider == nil || series.key.lowercased() == selectedProvider
            }
            let slice = NaraUsageDateSlice.resolve(
                labels: overview.fullDailyLabels,
                range: selectedRange,
                now: Date(),
                timezoneIdentifier: overview.timezone
            )
            let labels = slice.currentIndices.compactMap { index in
                index < overview.fullDailyLabels.count ? overview.fullDailyLabels[index] : nil
            }
            let isFullRange = labels.count == overview.fullDailyLabels.count || overview.fullDailyLabels.isEmpty
            let accountResult = NaraUsageAccountBreakdown.compute(
                overview: overview,
                isTokens: isTokens,
                selectedProvider: selectedProvider,
                sliceLabels: Set(labels),
                hasAllDays: !overview.fullDailyLabels.isEmpty,
                isFullRange: isFullRange,
                providers: providers
            )
            let seriesSummaries = Dictionary(
                uniqueKeysWithValues: matchingSeries.map { series in
                    let providerKey = (series.provider ?? series.key).trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                    return (
                        series.id,
                        NaraUsageSeriesSliceSummary.evaluate(
                            series: series,
                            indices: slice.currentIndices,
                            accountHasKnownCost: accountResult.knownCostProviders.contains(providerKey),
                            accountHasUnpriced: accountResult.unpricedProviders.contains(providerKey),
                            isFullRange: isFullRange
                        )
                    )
                }
            )
            let overviewHasUnpriced = overview.costStatus == "unknown"
                || overview.costStatus == "partial"
                || overview.unpricedTurnCount > 0
            let showEarlyFallback = matchingSeries.isEmpty && selectedProvider == nil && (!isTokens || overview.fullDailyLabels.isEmpty)
            let fallback = showEarlyFallback ? NaraUsageMetricsNotice.periodFallback(
                overview: overview,
                labels: labels,
                accountResult: accountResult,
                isTokens: isTokens
            ) : nil
            let sliceCostState = NaraUsageMetricsNotice.evaluateSeriesSliceCostState(
                overview: overview,
                matchingSeries: matchingSeries,
                seriesSummaries: seriesSummaries,
                indices: slice.currentIndices,
                isTokens: isTokens,
                accountResult: accountResult
            )
            let bodyHasPartial: Bool = {
                if isTokens || (matchingSeries.isEmpty && selectedProvider != nil) {
                    return false
                }
                return fallback?.state.isPartial ?? sliceCostState.isPartial
            }()

            if matchingSeries.isEmpty && selectedProvider != nil {
                if NaraUsageMetricsNotice.shouldShowEmptyNote(
                    matchingSeriesEmpty: matchingSeries.isEmpty,
                    hasSelectedProvider: selectedProvider != nil,
                    accountRowsEmpty: accountResult.rows.isEmpty
                ) {
                    NaraNote(message: "여기에는 아직 사용 기록이 없어요.", tone: .neutral)
                }
            } else if let fallback {
                let fallbackUnpriced = fallback.state.isUnpriced
                let fallbackTotal = isTokens
                    ? NaraUsageFormatters.tokenCount(overview.totalTokens ?? 0)
                    : (fallbackUnpriced ? "가격을 몰라요" : UsageFormat.usd(fallback.cost))
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(verbatim: fallbackTotal)
                        .font(AgentFlowFont.display)
                        .accessibilityIdentifier("nara-usage-metric-total")
                        .monospacedDigit()
                        .foregroundStyle(palette.fg)
                    if let first = labels.first, let last = labels.last {
                        Text(verbatim: "\(NaraUsageFormatters.shortDayLabel(first)) – \(NaraUsageFormatters.shortDayLabel(last))")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                }
            } else {
                let dailyValues: [Double] = {
                    if slice.currentIndices.isEmpty {
                        return []
                    }
                    let baseCount = slice.currentIndices.count
                    if matchingSeries.isEmpty {
                        if isTokens {
                            return slice.currentIndices.map { index in
                                index < overview.fullDailyTokens.count ? Double(overview.fullDailyTokens[index]) : 0
                            }
                        }
                        return slice.currentIndices.map { index in
                            index < overview.fullDailyUsd.count ? overview.fullDailyUsd[index] : 0
                        }
                    }
                    var summed = [Double](repeating: 0, count: baseCount)
                    for series in matchingSeries {
                        let hasDailyResolved = !series.dailyResolvedCostUsd.isEmpty
                        for (offset, index) in slice.currentIndices.enumerated() {
                            if isTokens {
                                if index < series.dailyTokens.count {
                                    summed[offset] += Double(series.dailyTokens[index])
                                }
                            } else if hasDailyResolved {
                                if index < series.dailyResolvedCostUsd.count,
                                   let resolved = series.dailyResolvedCostUsd[index] {
                                    summed[offset] += resolved
                                } else if index < series.dailyCostUsd.count,
                                          series.dailyCostUsd[index] > 0 {
                                    summed[offset] += series.dailyCostUsd[index]
                                }
                            } else if index < series.dailyCostUsd.count {
                                summed[offset] += series.dailyCostUsd[index]
                            }
                        }
                    }
                    return summed
                }()
                let totalValue = dailyValues.reduce(0, +)
                let isSlicePartial = sliceCostState.isPartial
                let isSliceUnpriced = sliceCostState.isUnpriced
                let isPreviousSliceUnpriced: Bool = {
                    if isTokens || slice.previousIndices.isEmpty { return false }
                    if matchingSeries.isEmpty {
                        let prevTokens = slice.previousIndices.reduce(0) { partial, index in
                            partial + (index < overview.fullDailyTokens.count ? overview.fullDailyTokens[index] : 0)
                        }
                        let prevCost = slice.previousIndices.reduce(0.0) { partial, index in
                            partial + (index < overview.fullDailyUsd.count ? overview.fullDailyUsd[index] : 0)
                        }
                        return overviewHasUnpriced && (prevCost > 0 || prevTokens > 0)
                    }
                    return matchingSeries.contains { series in
                        let summary = NaraUsageSeriesSliceSummary.evaluate(series: series, indices: slice.previousIndices)
                        return summary.isUnpriced || summary.isPartial
                    }
                }()
                let previousValue: Double? = {
                    guard !slice.previousIndices.isEmpty, !isSliceUnpriced, !isSlicePartial, !isPreviousSliceUnpriced else { return nil }
                    if matchingSeries.isEmpty {
                        return slice.previousIndices.reduce(0.0) { partial, index in
                            if isTokens {
                                return partial + (index < overview.fullDailyTokens.count ? Double(overview.fullDailyTokens[index]) : 0)
                            }
                            return partial + (index < overview.fullDailyUsd.count ? overview.fullDailyUsd[index] : 0)
                        }
                    }
                    var total = 0.0
                    for series in matchingSeries {
                        if isTokens {
                            total += Double(slice.previousIndices.reduce(0) { partial, index in
                                partial + (index < series.dailyTokens.count ? series.dailyTokens[index] : 0)
                            })
                        } else {
                            total += NaraUsageSeriesSliceSummary.evaluate(series: series, indices: slice.previousIndices).costUsd
                        }
                    }
                    return total
                }()
                let comparisonText: String? = {
                    if isSliceUnpriced { return nil }
                    if let previousValue, let priorLabel = slice.priorLabelKo {
                        let formatted = isTokens
                            ? NaraUsageFormatters.tokenCount(Int(previousValue.rounded()))
                            : UsageFormat.usd(previousValue)
                        return "\(priorLabel) \(formatted)"
                    }
                    if let first = labels.first, let last = labels.last {
                        return "\(NaraUsageFormatters.shortDayLabel(first)) – \(NaraUsageFormatters.shortDayLabel(last))"
                    }
                    return nil
                }()

                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(verbatim: isSliceUnpriced
                        ? "가격을 몰라요"
                        : (isTokens ? NaraUsageFormatters.tokenCount(Int(totalValue.rounded())) : UsageFormat.usd(totalValue)))
                        .font(AgentFlowFont.display)
                        .accessibilityIdentifier("nara-usage-metric-total")
                        .monospacedDigit()
                        .foregroundStyle(palette.fg)
                    if let comparisonText {
                        Text(verbatim: comparisonText)
                            .font(AgentFlowFont.xxs)
                            .monospacedDigit()
                            .foregroundStyle(palette.fg3)
                    }
                }

                if isTokens,
                   let input = overview.inputTokens,
                   let output = overview.outputTokens,
                   let cacheRead = overview.cacheReadTokens,
                   selectedProvider == nil,
                   labels.count == overview.fullDailyLabels.count,
                   !labels.isEmpty {
                    HStack(spacing: AgentFlowSpace.u3) {
                        tokenStat(label: "입력", value: input, palette: palette)
                        tokenStat(label: "출력", value: output, palette: palette)
                        tokenStat(label: "캐시", value: cacheRead, palette: palette)
                    }
                }

                if selectedRange != .day && !isSliceUnpriced && !dailyValues.isEmpty {
                    NaraUsageDailyBars(
                        values: dailyValues,
                        firstLabel: labels.first.map(NaraUsageFormatters.shortDayLabel),
                        lastLabel: labels.last.map(NaraUsageFormatters.shortDayLabel)
                    )
                }

                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    ForEach(matchingSeries) { series in
                        let summary = seriesSummaries[series.id]
                            ?? NaraUsageSeriesSliceSummary.evaluate(series: series, indices: slice.currentIndices)
                        let seriesUnpriced = !isTokens && summary.isUnpriced
                        let formatted = seriesUnpriced
                            ? "가격을 몰라요"
                            : (isTokens ? NaraUsageFormatters.tokenCount(summary.tokens) : UsageFormat.usd(summary.costUsd))
                        let share: Double? = {
                            if isTokens {
                                return totalValue > 0 ? (Double(summary.tokens) / totalValue) : nil
                            }
                            if isSliceUnpriced || isSlicePartial || seriesUnpriced || totalValue <= 0 {
                                return nil
                            }
                            return summary.costUsd / totalValue
                        }()
                        NaraUsageBreakdownCard(
                            providerId: series.provider ?? series.key,
                            providerName: series.label,
                            totalLabel: formatted,
                            shareFraction: share
                        )
                    }
                }

                if selectedProvider == nil && !overview.modelSeries.isEmpty {
                    let modelRows = overview.modelSeries.map { model -> (label: String, value: String) in
                        let modelSummary = NaraUsageSeriesSliceSummary.evaluate(
                            series: model,
                            indices: slice.currentIndices,
                            isFullRange: isFullRange
                        )
                        let valueText: String
                        if isTokens {
                            valueText = NaraUsageFormatters.tokenCount(modelSummary.tokens)
                        } else if modelSummary.isUnpriced {
                            valueText = "가격 모름"
                        } else {
                            valueText = UsageFormat.usd(modelSummary.costUsd)
                        }
                        return (label: model.label, value: valueText)
                    }
                    NaraUsageBreakdownCard(
                        providerName: "모델별",
                        totalLabel: isTokens ? NaraUsageFormatters.tokenCount(Int(totalValue.rounded())) : (isSliceUnpriced ? "가격을 몰라요" : UsageFormat.usd(totalValue)),
                        rows: modelRows,
                        showsBadge: false
                    )
                }

                if !isTokens && overview.billedBySubscription {
                    Text("구독은 API 값으로 셈했어요.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                } else if isTokens {
                    Text("캐시는 앞에서 읽은 글을 다시 쓴 양이에요.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
            }
            accountBreakdownSection(result: accountResult, palette: palette)
            if NaraUsageMetricsNotice.shouldShowPartialHint(
                isTokens: isTokens,
                bodyHasPartial: bodyHasPartial,
                accountHasPartial: accountResult.hasPartialUnpriced
            ) {
                Text("가격을 모르는 모델은 합계에서 뺐어요.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
        }
        if hasRefreshError,
           let staleMessage = NaraUsageStaleCopy.bannerMessage(
               failedHostNames: resolvedStaleHostNames(groups: [], hostLabel: hostLabel, hasRefreshError: true),
               isOffline: !isOnline
           ) {
            NaraUsageStaleBanner(message: staleMessage)
        }
    }

    private func tokenStat(label: String, value: Int, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u1) {
            Text(verbatim: label)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
            Text(verbatim: NaraUsageFormatters.tokenCount(value))
                .font(AgentFlowFont.xxs.weight(.semibold))
                .monospacedDigit()
                .foregroundStyle(palette.fg2)
        }
    }

    @ViewBuilder
    private func accountBreakdownSection(
        result: NaraUsageAccountBreakdown.Result,
        palette: AgentFlowPalette
    ) -> some View {
        if !result.rows.isEmpty {
            NaraUsageBreakdownCard(
                providerName: "계정별",
                totalLabel: result.totalLabel,
                rows: result.rows.map { ($0.label, $0.value) },
                showsBadge: false
            )
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("nara-usage-account-breakdown")
        } else if let message = result.emptyMessage {
            Text(verbatim: message)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .accessibilityIdentifier("nara-usage-account-breakdown-unavailable")
        }
    }

    private func refreshRow(overview: UsageOverview, isLoading: Bool, canRefresh: Bool) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let visibleSummaries = overview.providerSummaries.filter { summary in
            selectedProvider == nil || summary.provider.lowercased() == selectedProvider
        }
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            Button {
                guard canRefresh else { return }
                let now = Date()
                if let waitSeconds = NaraUsageCooldown.minimumRemainingSeconds(
                    summaries: visibleSummaries,
                    now: now
                ) {
                    cooldownUntil = now.addingTimeInterval(TimeInterval(waitSeconds))
                } else {
                    cooldownUntil = nil
                }
                store.send(.load)
            } label: {
                HStack(spacing: AgentFlowSpace.u3) {
                    if isLoading {
                        ProgressView()
                            .frame(width: AgentFlowComponentSize.iconLg, height: AgentFlowComponentSize.iconLg)
                    } else {
                        Image(systemName: "arrow.clockwise")
                            .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                            .foregroundStyle(canRefresh ? palette.fg2 : palette.fg4)
                            .frame(width: AgentFlowComponentSize.iconLg, height: AgentFlowComponentSize.iconLg)
                    }
                    Text(isLoading ? "다시 재는 중" : "다시 재기")
                        .font(AgentFlowFont.ui.weight(.medium))
                        .foregroundStyle(canRefresh ? palette.fg : palette.fg4)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
                .background(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                        .fill(palette.lift)
                )
            }
            .buttonStyle(.plain)
            .disabled(!canRefresh)
            .accessibilityIdentifier("nara-usage-refresh")

            if let cooldownUntil {
                TimelineView(.periodic(from: .now, by: 1)) { context in
                    let remaining = Int(ceil(cooldownUntil.timeIntervalSince(context.date)))
                    if remaining > 0 {
                        Text(verbatim: "\(remaining)초 뒤에 다시 잴 수 있어요.")
                            .font(AgentFlowFont.xxs)
                            .monospacedDigit()
                            .foregroundStyle(palette.fg3)
                            .padding(.horizontal, AgentFlowSpace.u2)
                    }
                }
                .task(id: cooldownUntil) {
                    let delay = cooldownUntil.timeIntervalSinceNow
                    if delay > 0 {
                        try? await Task.sleep(for: .seconds(delay + 0.1))
                    }
                    if !Task.isCancelled {
                        self.cooldownUntil = nil
                    }
                }
            }
        }
    }

    private func resolvedStaleHostNames(
        groups: [NaraUsageProviderGroup],
        hostLabel: String?,
        hasRefreshError: Bool
    ) -> [String] {
        let hasStale = hasRefreshError || groups.contains { group in
            group.accounts.contains(where: \.isStale)
        }
        guard hasStale else { return [] }
        let name = hostLabel?.trimmingCharacters(in: .whitespacesAndNewlines)
        return [(name?.isEmpty == false ? name! : "컴퓨터")]
    }
}

public struct UsageSheetHostView: View {
    public static let sheetId = "usage-sheet"

    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    private let router: AppRouter
    private let store: UsageStore
    private let connection: ConnectionStore
    private let isOnline: Bool
    private let hostLinkPhase: HostLinkState.Phase
    private let hostLinkName: String?
    private let hostLinkLastConfirmedAt: Date?
    private let onRetryConnection: (() -> Void)?
    @State private var presentsSheet = false
    @State private var pendingOpenBudgetSettings = false
    @State private var pendingOpenPairing = false

    public init(
        router: AppRouter,
        store: UsageStore,
        connection: ConnectionStore,
        isOnline: Bool,
        hostLinkPhase: HostLinkState.Phase = .connected,
        hostLinkName: String? = nil,
        hostLinkLastConfirmedAt: Date? = nil,
        onRetryConnection: (() -> Void)? = nil
    ) {
        self.router = router
        self.store = store
        self.connection = connection
        self.isOnline = isOnline
        self.hostLinkPhase = hostLinkPhase
        self.hostLinkName = hostLinkName
        self.hostLinkLastConfirmedAt = hostLinkLastConfirmedAt
        self.onRetryConnection = onRetryConnection
    }

    private func openPairingAfterDismiss() {
        pendingOpenBudgetSettings = false
        pendingOpenPairing = true
        presentsSheet = false
        sheetCoordinator?.dismissSheet(id: Self.sheetId)
        router.isUsagePresented = false
    }

    private func handleSheetDismiss() {
        sheetCoordinator?.dismissSheet(id: Self.sheetId)
        if router.isUsagePresented {
            router.isUsagePresented = false
        }
        if pendingOpenPairing {
            pendingOpenPairing = false
            Task { @MainActor in
                router.isPairingPresented = true
            }
        } else if pendingOpenBudgetSettings {
            pendingOpenBudgetSettings = false
            Task { @MainActor in
                router.push(.usage)
            }
        }
    }

    public var body: some View {
        Color.clear
            .frame(width: 0, height: 0)
            .accessibilityHidden(true)
            .onChange(of: router.isUsagePresented, initial: true) { _, isOpen in
                if isOpen {
                    pendingOpenBudgetSettings = false
                    pendingOpenPairing = false
                    if let sheetCoordinator {
                        if sheetCoordinator.activeSheetId == Self.sheetId || sheetCoordinator.presentSheet(id: Self.sheetId) {
                            presentsSheet = true
                            store.send(.load)
                        } else {
                            presentsSheet = false
                        }
                    } else {
                        presentsSheet = true
                        store.send(.load)
                    }
                } else {
                    presentsSheet = false
                    sheetCoordinator?.dismissSheet(id: Self.sheetId)
                }
            }
            .onChange(of: hostLinkPhase) { oldPhase, newPhase in
                if presentsSheet && oldPhase != .connected && newPhase == .connected {
                    store.send(.load)
                }
            }
            #if os(iOS)
            .fullScreenCover(isPresented: $presentsSheet, onDismiss: handleSheetDismiss) {
                NaraUsageSheetView(
                    store: store,
                    connection: connection,
                    isOnline: isOnline,
                    hostLinkPhase: hostLinkPhase,
                    hostLinkName: hostLinkName,
                    hostLinkLastConfirmedAt: hostLinkLastConfirmedAt,
                    onOpenBudgetSettings: {
                        pendingOpenPairing = false
                        pendingOpenBudgetSettings = true
                        presentsSheet = false
                        sheetCoordinator?.dismissSheet(id: Self.sheetId)
                        router.isUsagePresented = false
                    },
                    onPair: openPairingAfterDismiss,
                    onReconnect: openPairingAfterDismiss,
                    onRetryConnection: onRetryConnection,
                    onClose: {
                        pendingOpenBudgetSettings = false
                        pendingOpenPairing = false
                        presentsSheet = false
                        sheetCoordinator?.dismissSheet(id: Self.sheetId)
                        router.isUsagePresented = false
                    }
                )
                .background(ModalAccessibilityScope())
            }
            #else
            .sheet(isPresented: $presentsSheet, onDismiss: handleSheetDismiss) {
                NaraUsageSheetView(
                    store: store,
                    connection: connection,
                    isOnline: isOnline,
                    hostLinkPhase: hostLinkPhase,
                    hostLinkName: hostLinkName,
                    hostLinkLastConfirmedAt: hostLinkLastConfirmedAt,
                    onOpenBudgetSettings: {
                        pendingOpenPairing = false
                        pendingOpenBudgetSettings = true
                        presentsSheet = false
                        sheetCoordinator?.dismissSheet(id: Self.sheetId)
                        router.isUsagePresented = false
                    },
                    onPair: openPairingAfterDismiss,
                    onReconnect: openPairingAfterDismiss,
                    onRetryConnection: onRetryConnection,
                    onClose: {
                        pendingOpenBudgetSettings = false
                        pendingOpenPairing = false
                        presentsSheet = false
                        sheetCoordinator?.dismissSheet(id: Self.sheetId)
                        router.isUsagePresented = false
                    }
                )
            }
            #endif
    }
}

#if os(iOS)
private struct ModalAccessibilityScope: UIViewControllerRepresentable {
    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    func makeUIViewController(context: Context) -> Controller {
        let controller = Controller()
        let coordinator = context.coordinator
        controller.onAppear = { [weak controller] postFocus in
            guard let controller else { return }
            coordinator.apply(from: controller, postFocus: postFocus)
        }
        controller.onDisappear = { [weak controller] in
            guard let controller else { return }
            coordinator.restoreIfDismissing(from: controller)
        }
        return controller
    }

    func updateUIViewController(_ uiViewController: Controller, context: Context) {
        context.coordinator.apply(from: uiViewController, postFocus: false)
    }

    static func dismantleUIViewController(_ uiViewController: Controller, coordinator: Coordinator) {
        coordinator.restore()
    }

    final class Controller: UIViewController {
        var onAppear: ((Bool) -> Void)?
        var onDisappear: (() -> Void)?

        override func loadView() {
            let emptyView = UIView(frame: .zero)
            emptyView.backgroundColor = .clear
            emptyView.isUserInteractionEnabled = false
            emptyView.isAccessibilityElement = false
            view = emptyView
        }

        override func viewWillAppear(_ animated: Bool) {
            super.viewWillAppear(animated)
            onAppear?(false)
        }

        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            onAppear?(true)
        }

        override func viewWillDisappear(_ animated: Bool) {
            super.viewWillDisappear(animated)
            onDisappear?()
        }

        override func viewDidDisappear(_ animated: Bool) {
            super.viewDidDisappear(animated)
            onDisappear?()
        }
    }

    @MainActor
    final class Coordinator {
        private struct SavedHiddenView {
            weak var view: UIView?
            let previous: Bool
        }

        private weak var trackedModalController: UIViewController?
        private weak var modalView: UIView?
        private var previousModalFlag: Bool?
        private var savedHiddenViews: [SavedHiddenView] = []
        private var hasPostedOpenFocus = false

        private func findModalController(from controller: UIViewController) -> UIViewController? {
            var current: UIViewController? = controller
            while let candidate = current {
                if candidate.presentingViewController != nil {
                    return candidate
                }
                current = candidate.parent
            }
            return nil
        }

        func apply(from controller: UIViewController, postFocus: Bool) {
            guard let modalVC = findModalController(from: controller),
                  let presentingVC = modalVC.presentingViewController,
                  let targetModalView = modalVC.view,
                  let targetPresentingView = presentingVC.view,
                  !targetModalView.isDescendant(of: targetPresentingView) else {
                return
            }

            if trackedModalController !== modalVC {
                restore()
                trackedModalController = modalVC
                modalView = targetModalView
                previousModalFlag = targetModalView.accessibilityViewIsModal
            }
            targetModalView.accessibilityViewIsModal = true

            let window = targetModalView.window ?? targetPresentingView.window
            var current: UIView? = targetPresentingView
            while let candidate = current,
                  candidate !== window,
                  !targetModalView.isDescendant(of: candidate) {
                if !savedHiddenViews.contains(where: { $0.view === candidate }) {
                    savedHiddenViews.append(
                        SavedHiddenView(view: candidate, previous: candidate.accessibilityElementsHidden)
                    )
                }
                candidate.accessibilityElementsHidden = true
                current = candidate.superview
            }

            if postFocus && !hasPostedOpenFocus {
                hasPostedOpenFocus = true
                UIAccessibility.post(notification: .screenChanged, argument: targetModalView)
            }
        }

        func restoreIfDismissing(from controller: UIViewController) {
            let modalIsGone = trackedModalController == nil
                || trackedModalController?.isBeingDismissed == true
                || trackedModalController?.isMovingFromParent == true
                || trackedModalController?.presentingViewController == nil
            if modalIsGone || controller.isBeingDismissed || controller.isMovingFromParent {
                restore()
            }
        }

        func restore() {
            guard trackedModalController != nil || modalView != nil || !savedHiddenViews.isEmpty else {
                return
            }
            let hiddenToRestore = savedHiddenViews
            let modalToRestore = modalView
            let previousModal = previousModalFlag ?? false
            savedHiddenViews.removeAll()
            modalView = nil
            previousModalFlag = nil
            trackedModalController = nil
            hasPostedOpenFocus = false

            for entry in hiddenToRestore {
                entry.view?.accessibilityElementsHidden = entry.previous
            }
            modalToRestore?.accessibilityViewIsModal = previousModal
            UIAccessibility.post(notification: .screenChanged, argument: nil)
        }
    }
}
#endif
