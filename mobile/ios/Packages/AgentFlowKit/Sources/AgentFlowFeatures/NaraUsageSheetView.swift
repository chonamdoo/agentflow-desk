import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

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

public struct NaraUsageSheetView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.verticalSizeClass) private var verticalSizeClass
    private let store: UsageStore
    private let connection: ConnectionStore?
    private let isOnline: Bool
    private let onClose: () -> Void

    @State private var selectedTab: NaraUsageTab = .limits
    @State private var selectedRange: NaraUsageRange = .week
    @State private var selectedHostId: String?
    @State private var selectedProvider: String?
    @State private var isFilterExpanded = false

    public init(
        store: UsageStore,
        connection: ConnectionStore? = nil,
        isOnline: Bool = true,
        onClose: @escaping () -> Void
    ) {
        self.store = store
        self.connection = connection
        self.isOnline = isOnline
        self.onClose = onClose
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isCompactLandscape = verticalSizeClass == .compact
        let hostOptions = resolvedHostOptions()
        let providerOptions = resolvedProviderOptions()
        let hasActiveFilter = selectedHostId != nil || selectedProvider != nil

        NaraSheet(
            title: "사용량",
            onClose: onClose,
            backgroundColor: palette.bg,
            showsHeader: false
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                header(
                    palette: palette,
                    isCompactLandscape: isCompactLandscape,
                    hasActiveFilter: hasActiveFilter
                )
                if isFilterExpanded {
                    NaraUsageFilterChips(
                        hostOptions: hostOptions,
                        providerOptions: providerOptions,
                        selectedHostId: $selectedHostId,
                        selectedProvider: $selectedProvider
                    )
                }
                NaraUsageContentView(
                    store: store,
                    connection: connection,
                    isOnline: isOnline,
                    selectedTab: $selectedTab,
                    selectedRange: $selectedRange,
                    selectedHostId: $selectedHostId,
                    selectedProvider: $selectedProvider,
                    showsEmbeddedTabBar: false
                )
            }
            .padding(.top, AgentFlowSpace.u1)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("nara-usage-sheet")
        }
        .presentationDetents([.large])
        .onDisappear {
            isFilterExpanded = false
        }
    }

    @ViewBuilder
    private func header(
        palette: AgentFlowPalette,
        isCompactLandscape: Bool,
        hasActiveFilter: Bool
    ) -> some View {
        if isCompactLandscape {
            HStack(spacing: AgentFlowSpace.u2) {
                Text("사용량")
                    .font(AgentFlowFont.h2)
                    .foregroundStyle(palette.fg)
                    .layoutPriority(1)
                NaraUsageTabs(selection: $selectedTab)
                filterButton(palette: palette, hasActiveFilter: hasActiveFilter)
                closeButton(palette: palette)
            }
        } else {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                HStack(spacing: AgentFlowSpace.u2) {
                    Text("사용량")
                        .font(AgentFlowFont.h2)
                        .foregroundStyle(palette.fg)
                    Spacer(minLength: AgentFlowSpace.u2)
                    filterButton(palette: palette, hasActiveFilter: hasActiveFilter)
                    closeButton(palette: palette)
                }
                NaraUsageTabs(selection: $selectedTab)
            }
        }
    }

    private func filterButton(palette: AgentFlowPalette, hasActiveFilter: Bool) -> some View {
        Button {
            isFilterExpanded.toggle()
        } label: {
            ZStack(alignment: .topTrailing) {
                Image(systemName: "line.3.horizontal.decrease")
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                    .foregroundStyle(isFilterExpanded ? palette.fg : palette.fg3)
                    .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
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
        .accessibilityLabel(hasActiveFilter ? "거르기, 적용 중" : "거르기")
        .accessibilityValue(isFilterExpanded ? "펼쳐짐" : "접힘")
        .accessibilityIdentifier("nara-usage-filter-toggle")
    }

    private func closeButton(palette: AgentFlowPalette) -> some View {
        Button(action: onClose) {
            Image(systemName: "xmark")
                .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                .foregroundStyle(palette.fg3)
                .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(NaraCopy.closeAction)
        .accessibilityIdentifier("nara-usage-close")
    }

    private func resolvedHostOptions() -> [NaraUsageFilterOption] {
        guard let profiles = connection?.state.profiles, !profiles.isEmpty else {
            if let active = connection?.state.activeProfile {
                return [NaraUsageFilterOption(id: active.id, label: active.label)]
            }
            return []
        }
        return profiles.map { NaraUsageFilterOption(id: $0.id, label: $0.label) }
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
    private let store: UsageStore
    private let connection: ConnectionStore?
    private let isOnline: Bool
    @Binding private var selectedTab: NaraUsageTab
    @Binding private var selectedRange: NaraUsageRange
    @Binding private var selectedHostId: String?
    @Binding private var selectedProvider: String?
    private let showsEmbeddedTabBar: Bool

    @State private var expandedAccountIds: Set<String> = []
    @State private var cooldownMessage: String?

    public init(
        store: UsageStore,
        connection: ConnectionStore? = nil,
        isOnline: Bool = true,
        selectedTab: Binding<NaraUsageTab>,
        selectedRange: Binding<NaraUsageRange>,
        selectedHostId: Binding<String?>,
        selectedProvider: Binding<String?>,
        showsEmbeddedTabBar: Bool = true
    ) {
        self.store = store
        self.connection = connection
        self.isOnline = isOnline
        self._selectedTab = selectedTab
        self._selectedRange = selectedRange
        self._selectedHostId = selectedHostId
        self._selectedProvider = selectedProvider
        self.showsEmbeddedTabBar = showsEmbeddedTabBar
    }

    public var body: some View {
        let state = store.state
        let activeHostId = connection?.state.activeProfile?.id
        let activeHostLabel = connection?.state.activeProfile?.label
        let hostMatchesFilter = selectedHostId == nil || selectedHostId == activeHostId

        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            if showsEmbeddedTabBar {
                NaraUsageTabs(selection: $selectedTab)
            }
            if !isOnline {
                NaraNote(
                    message: "연결이 끊겨서 마지막으로 받은 값을 보여 줘요.",
                    reason: "연결되면 다시 잴 수 있어요.",
                    tone: .offline
                )
            }
            if state.overview == nil, state.isLoading {
                ProgressView()
                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg * 2)
            } else if state.overview == nil, let error = state.errorMessage {
                NaraNote(
                    message: "사용량을 불러오지 못했어요",
                    reason: error,
                    tone: .failed,
                    actionTitle: NaraCopy.retryAction,
                    actionIdentifier: "usage-retry-button",
                    onAction: { store.send(.load) }
                )
            } else if let overview = state.overview {
                switch selectedTab {
                case .limits:
                    limitsContent(
                        overview: overview,
                        hostLabel: activeHostLabel,
                        hostMatchesFilter: hostMatchesFilter,
                        hasRefreshError: state.errorMessage != nil
                    )
                case .cost:
                    metricsContent(
                        overview: overview,
                        isTokens: false,
                        hostMatchesFilter: hostMatchesFilter
                    )
                case .tokens:
                    metricsContent(
                        overview: overview,
                        isTokens: true,
                        hostMatchesFilter: hostMatchesFilter
                    )
                }
                refreshRow(overview: overview, isLoading: state.isLoading)
            } else {
                NaraNote(
                    message: "아직 확인된 사용량이 없어요",
                    reason: "연결된 컴퓨터에서 사용량 정보를 받으면 여기에 보여 줘요.",
                    tone: .neutral
                )
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder
    private func limitsContent(
        overview: UsageOverview,
        hostLabel: String?,
        hostMatchesFilter: Bool,
        hasRefreshError: Bool
    ) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let now = Date()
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
            } else {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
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
            }

            if hasAnyPaceTick {
                Text("세로 눈금은 초기화까지 남은 시간이에요. 막대가 눈금보다 길면 여유가 있어요.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }

            if let staleMessage = NaraUsageStaleCopy.bannerMessage(
                failedHostNames: staleHostNames,
                isOffline: !isOnline
            ) {
                NaraUsageStaleBanner(message: staleMessage)
            }
        }
    }

    private func providerCard(
        group: NaraUsageProviderGroup,
        warnRemainingPercent: Int,
        hostLabel: String?,
        now: Date,
        palette: AgentFlowPalette
    ) -> some View {
        NaraUsageProviderCard(providerName: group.displayName) {
            if group.accounts.isEmpty {
                Text(verbatim: NaraUsageGrouping.unavailableCopy(for: group.unavailableReason))
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            } else {
                if let primary = group.primaryAccount {
                    accountHeaderLine(account: primary, hostLabel: hostLabel, now: now, palette: palette)
                    if primary.billingInactive {
                        billingInactiveBadge(palette: palette)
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
        hostMatchesFilter: Bool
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
            let daySlice = selectedRange.dayCount
            let labels = Array(overview.fullDailyLabels.suffix(daySlice))
            let hasAllUnpriced = !isTokens && overview.costStatus == "unknown"
            let hasSomeUnpriced = !isTokens && overview.unpricedTurnCount > 0 && !hasAllUnpriced

            if matchingSeries.isEmpty && overview.fullDailyLabels.isEmpty {
                let fallbackTotal = isTokens
                    ? NaraUsageFormatters.tokenCount(overview.totalTokens ?? 0)
                    : (hasAllUnpriced ? "가격을 몰라요" : UsageFormat.usd(overview.resolvedCostUsd ?? overview.totalCostUsd))
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(verbatim: fallbackTotal)
                        .font(AgentFlowFont.display)
                        .monospacedDigit()
                        .foregroundStyle(palette.fg)
                    Text(verbatim: "\(NaraUsageFormatters.shortDayLabel(overview.rangeFrom)) – \(NaraUsageFormatters.shortDayLabel(overview.rangeTo))")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
            } else if matchingSeries.isEmpty && selectedProvider != nil {
                NaraNote(message: "여기에는 아직 사용 기록이 없어요.", tone: .neutral)
            } else {
                let dailyValues: [Double] = {
                    let baseCount = max(labels.count, 1)
                    if matchingSeries.isEmpty {
                        if isTokens {
                            return Array(overview.fullDailyTokens.suffix(daySlice)).map(Double.init)
                        }
                        return Array(overview.fullDailyUsd.suffix(daySlice))
                    }
                    var summed = [Double](repeating: 0, count: baseCount)
                    for series in matchingSeries {
                        let source = isTokens
                            ? series.dailyTokens.suffix(daySlice).map(Double.init)
                            : series.dailyCostUsd.suffix(daySlice)
                        let offset = max(0, baseCount - source.count)
                        for (index, value) in source.enumerated() where index + offset < baseCount {
                            summed[index + offset] += value
                        }
                    }
                    return summed
                }()
                let totalValue = dailyValues.reduce(0, +)
                let previousValue: Double? = {
                    guard selectedRange != .month, !hasAllUnpriced else { return nil }
                    let priorCount = daySlice * 2
                    let fullValues: [Double] = {
                        if matchingSeries.isEmpty {
                            let source = isTokens ? overview.fullDailyTokens.map(Double.init) : overview.fullDailyUsd
                            return Array(source.suffix(priorCount))
                        }
                        let length = overview.fullDailyLabels.count
                        var combined = [Double](repeating: 0, count: length)
                        for series in matchingSeries {
                            let source = isTokens ? series.dailyTokens.map(Double.init) : series.dailyCostUsd
                            for (index, value) in source.enumerated() where index < length {
                                combined[index] += value
                            }
                        }
                        return Array(combined.suffix(priorCount))
                    }()
                    guard fullValues.count > daySlice else { return nil }
                    return fullValues.dropLast(daySlice).reduce(0, +)
                }()
                let comparisonText: String? = {
                    if hasAllUnpriced { return nil }
                    if let previousValue {
                        let priorLabel = selectedRange == .day ? "어제" : "지난주"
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
                    Text(verbatim: hasAllUnpriced
                        ? "가격을 몰라요"
                        : (isTokens ? NaraUsageFormatters.tokenCount(Int(totalValue.rounded())) : UsageFormat.usd(totalValue)))
                        .font(AgentFlowFont.display)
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
                   selectedRange == .month {
                    HStack(spacing: AgentFlowSpace.u3) {
                        tokenStat(label: "입력", value: input, palette: palette)
                        tokenStat(label: "출력", value: output, palette: palette)
                        tokenStat(label: "캐시", value: cacheRead, palette: palette)
                    }
                }

                if selectedRange != .day && !hasAllUnpriced && !dailyValues.isEmpty {
                    NaraUsageDailyBars(
                        values: dailyValues,
                        firstLabel: labels.first.map(NaraUsageFormatters.shortDayLabel),
                        lastLabel: labels.last.map(NaraUsageFormatters.shortDayLabel)
                    )
                }

                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    ForEach(matchingSeries) { series in
                        let seriesValue = isTokens
                            ? Double(series.dailyTokens.suffix(daySlice).reduce(0, +))
                            : series.dailyCostUsd.suffix(daySlice).reduce(0, +)
                        let formatted = hasAllUnpriced
                            ? "가격을 몰라요"
                            : (isTokens ? NaraUsageFormatters.tokenCount(Int(seriesValue.rounded())) : UsageFormat.usd(seriesValue))
                        let share = (!hasAllUnpriced && totalValue > 0) ? (seriesValue / totalValue) : nil
                        NaraUsageBreakdownCard(
                            providerName: series.label,
                            totalLabel: formatted,
                            shareFraction: share
                        )
                    }
                }

                if selectedProvider == nil && !overview.modelSeries.isEmpty {
                    let modelRows = overview.modelSeries.map { model -> (label: String, value: String) in
                        let valueText: String
                        if hasAllUnpriced {
                            valueText = "가격 모름"
                        } else if isTokens {
                            valueText = NaraUsageFormatters.tokenCount(model.dailyTokens.suffix(daySlice).reduce(0, +))
                        } else {
                            valueText = UsageFormat.usd(model.dailyCostUsd.suffix(daySlice).reduce(0, +))
                        }
                        return (label: model.label, value: valueText)
                    }
                    NaraUsageBreakdownCard(
                        providerName: "모델별",
                        totalLabel: isTokens ? NaraUsageFormatters.tokenCount(Int(totalValue.rounded())) : (hasAllUnpriced ? "가격을 몰라요" : UsageFormat.usd(totalValue)),
                        rows: modelRows
                    )
                }

                if hasSomeUnpriced {
                    Text("가격을 모르는 모델은 합계에서 뺐어요.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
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

    private func refreshRow(overview: UsageOverview, isLoading: Bool) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            Button {
                guard isOnline, !isLoading else { return }
                let now = Date()
                if let allowedAt = overview.nextFetchAllowedAt, allowedAt > now {
                    let seconds = max(1, Int(ceil(allowedAt.timeIntervalSince(now))))
                    cooldownMessage = "\(seconds)초 뒤에 다시 잴 수 있어요."
                    return
                }
                cooldownMessage = nil
                store.send(.load)
            } label: {
                HStack(spacing: AgentFlowSpace.u3) {
                    if isLoading {
                        ProgressView()
                            .frame(width: AgentFlowComponentSize.iconLg, height: AgentFlowComponentSize.iconLg)
                    } else {
                        Image(systemName: "arrow.clockwise")
                            .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                            .foregroundStyle(isOnline ? palette.fg2 : palette.fg4)
                            .frame(width: AgentFlowComponentSize.iconLg, height: AgentFlowComponentSize.iconLg)
                    }
                    Text(isLoading ? "다시 재는 중" : "다시 재기")
                        .font(AgentFlowFont.ui.weight(.medium))
                        .foregroundStyle(isOnline ? palette.fg : palette.fg4)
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
            .disabled(!isOnline || isLoading)
            .accessibilityIdentifier("nara-usage-refresh")

            if let cooldownMessage {
                Text(verbatim: cooldownMessage)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .padding(.horizontal, AgentFlowSpace.u2)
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
    @State private var presentsSheet = false

    public init(
        router: AppRouter,
        store: UsageStore,
        connection: ConnectionStore,
        isOnline: Bool
    ) {
        self.router = router
        self.store = store
        self.connection = connection
        self.isOnline = isOnline
    }

    public var body: some View {
        Color.clear
            .frame(width: 0, height: 0)
            .accessibilityHidden(true)
            .onChange(of: router.isUsagePresented, initial: true) { _, isOpen in
                if isOpen {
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
            .sheet(isPresented: $presentsSheet, onDismiss: {
                sheetCoordinator?.dismissSheet(id: Self.sheetId)
                if router.isUsagePresented {
                    router.isUsagePresented = false
                }
            }) {
                NaraUsageSheetView(
                    store: store,
                    connection: connection,
                    isOnline: isOnline,
                    onClose: {
                        presentsSheet = false
                        sheetCoordinator?.dismissSheet(id: Self.sheetId)
                        router.isUsagePresented = false
                    }
                )
            }
    }
}
