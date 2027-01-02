import AgentFlowDomain
import SwiftUI

public enum NaraUsageTab: String, CaseIterable, Identifiable, Sendable {
    case limits
    case tokens
    case cost

    public var id: String { rawValue }

    public var labelKo: String {
        switch self {
        case .limits: return "한도"
        case .tokens: return "토큰"
        case .cost: return "비용"
        }
    }
}

public enum NaraUsageGroupMode: String, CaseIterable, Identifiable, Sendable {
    case byProvider
    case byAccount

    public var id: String { rawValue }

    public var labelKo: String {
        switch self {
        case .byProvider: return "프로바이더별"
        case .byAccount: return "계정별"
        }
    }
}

public enum NaraUsageRange: String, CaseIterable, Identifiable, Sendable {
    case day
    case week
    case month

    public var id: String { rawValue }

    public var labelKo: String {
        switch self {
        case .day: return "오늘"
        case .week: return "이번 주"
        case .month: return "이번 달"
        }
    }

    public var dayCount: Int {
        switch self {
        case .day: return 1
        case .week: return 7
        case .month: return 30
        }
    }
}

public enum NaraUsagePace: String, Equatable, Sendable {
    case comfortable
    case onPace
    case fastBurn

    public var labelKo: String {
        switch self {
        case .comfortable: return "여유 있음"
        case .onPace: return "적정 속도"
        case .fastBurn: return "빠른 소진"
        }
    }
}

public enum NaraUsagePaceMath {
    public static func timeRemainingFraction(
        resetsAt: Date?,
        windowMinutes: Int?,
        now: Date
    ) -> Double? {
        guard let resetsAt, let windowMinutes, windowMinutes > 0 else {
            return nil
        }
        let durationSeconds = Double(windowMinutes) * 60
        let remainingSeconds = resetsAt.timeIntervalSince(now)
        if remainingSeconds <= 0 {
            return nil
        }
        return min(1, remainingSeconds / durationSeconds)
    }

    public static func timeRemainingPercent(
        resetsAt: Date?,
        windowMinutes: Int?,
        now: Date
    ) -> Double? {
        guard let fraction = timeRemainingFraction(
            resetsAt: resetsAt,
            windowMinutes: windowMinutes,
            now: now
        ) else {
            return nil
        }
        return (fraction * 1000).rounded() / 10
    }

    public static func pace(
        remainingPercent: Int?,
        resetsAt: Date?,
        windowMinutes: Int?,
        now: Date
    ) -> NaraUsagePace? {
        guard let remainingPercent,
              let timePercent = timeRemainingPercent(
                  resetsAt: resetsAt,
                  windowMinutes: windowMinutes,
                  now: now
              ) else {
            return nil
        }
        return pace(remainingPercent: remainingPercent, timeRemainingPercent: timePercent)
    }

    public static func pace(
        remainingPercent: Int,
        timeRemainingPercent: Double
    ) -> NaraUsagePace {
        let remaining = Double(remainingPercent)
        if remaining - timeRemainingPercent > 5 {
            return .comfortable
        }
        if timeRemainingPercent - remaining > 5 {
            return .fastBurn
        }
        return .onPace
    }

    public static func isLowWarning(
        remainingPercent: Int?,
        warnRemainingPercent: Int
    ) -> Bool {
        guard let remainingPercent else { return false }
        return remainingPercent > 0 && remainingPercent <= warnRemainingPercent
    }
}

public struct NaraUsageDateSlice: Equatable, Sendable {
    public let currentIndices: [Int]
    public let previousIndices: [Int]
    public let priorLabelKo: String?

    public init(currentIndices: [Int], previousIndices: [Int], priorLabelKo: String?) {
        self.currentIndices = currentIndices
        self.previousIndices = previousIndices
        self.priorLabelKo = priorLabelKo
    }

    public static func resolve(
        labels: [String],
        range: NaraUsageRange,
        now: Date,
        timezoneIdentifier: String? = nil
    ) -> NaraUsageDateSlice {
        guard !labels.isEmpty else {
            return NaraUsageDateSlice(currentIndices: [], previousIndices: [], priorLabelKo: nil)
        }
        var calendar = Calendar(identifier: .gregorian)
        calendar.firstWeekday = 2
        if let timezoneIdentifier, let tz = TimeZone(identifier: timezoneIdentifier) {
            calendar.timeZone = tz
        } else {
            calendar.timeZone = .current
        }
        let todayStart = calendar.startOfDay(for: now)
        let todayKey = dayKey(from: todayStart, calendar: calendar)

        func indices(from startKey: String, through endKey: String) -> [Int] {
            labels.enumerated().compactMap { index, label in
                (label >= startKey && label <= endKey) ? index : nil
            }
        }

        switch range {
        case .day:
            let current = indices(from: todayKey, through: todayKey)
            let yesterday = calendar.date(byAdding: .day, value: -1, to: todayStart) ?? todayStart
            let yesterdayKey = dayKey(from: yesterday, calendar: calendar)
            let previous = indices(from: yesterdayKey, through: yesterdayKey)
            return NaraUsageDateSlice(
                currentIndices: current,
                previousIndices: previous,
                priorLabelKo: previous.isEmpty ? nil : "어제"
            )
        case .week:
            let weekComponents = calendar.dateComponents([.yearForWeekOfYear, .weekOfYear], from: todayStart)
            let weekStart = calendar.date(from: weekComponents) ?? todayStart
            let startKey = dayKey(from: weekStart, calendar: calendar)
            let current = indices(from: startKey, through: todayKey)
            let prevStart = calendar.date(byAdding: .day, value: -7, to: weekStart) ?? weekStart
            let prevEnd = calendar.date(byAdding: .day, value: -1, to: weekStart) ?? weekStart
            let previous = indices(from: dayKey(from: prevStart, calendar: calendar), through: dayKey(from: prevEnd, calendar: calendar))
            return NaraUsageDateSlice(
                currentIndices: current,
                previousIndices: previous,
                priorLabelKo: previous.isEmpty ? nil : "지난주"
            )
        case .month:
            let monthComponents = calendar.dateComponents([.year, .month], from: todayStart)
            let monthStart = calendar.date(from: DateComponents(year: monthComponents.year, month: monthComponents.month, day: 1)) ?? todayStart
            let startKey = dayKey(from: monthStart, calendar: calendar)
            let current = indices(from: startKey, through: todayKey)
            let prevMonthEnd = calendar.date(byAdding: .day, value: -1, to: monthStart) ?? monthStart
            let prevMonthComponents = calendar.dateComponents([.year, .month], from: prevMonthEnd)
            let prevMonthStart = calendar.date(from: DateComponents(year: prevMonthComponents.year, month: prevMonthComponents.month, day: 1)) ?? prevMonthEnd
            let previous = indices(from: dayKey(from: prevMonthStart, calendar: calendar), through: dayKey(from: prevMonthEnd, calendar: calendar))
            return NaraUsageDateSlice(
                currentIndices: current,
                previousIndices: previous,
                priorLabelKo: previous.isEmpty ? nil : "지난달"
            )
        }
    }

    private static func dayKey(from date: Date, calendar: Calendar) -> String {
        let components = calendar.dateComponents([.year, .month, .day], from: date)
        return String(
            format: "%04d-%02d-%02d",
            components.year ?? 1970,
            components.month ?? 1,
            components.day ?? 1
        )
    }
}

public struct NaraUsageSeriesSliceSummary: Equatable, Sendable {
    public let costUsd: Double
    public let tokens: Int
    public let isUnpriced: Bool
    public let isPartial: Bool
    public let hasKnownCost: Bool

    public init(
        costUsd: Double,
        tokens: Int,
        isUnpriced: Bool,
        isPartial: Bool = false,
        hasKnownCost: Bool? = nil
    ) {
        self.costUsd = costUsd
        self.tokens = tokens
        self.isUnpriced = isUnpriced
        self.isPartial = isPartial
        self.hasKnownCost = hasKnownCost ?? (!isUnpriced && (costUsd > 0 || isPartial))
    }

    public static func evaluate(
        series: UsageSeriesBreakdown,
        indices: [Int],
        accountHasKnownCost: Bool = false,
        accountHasUnpriced: Bool = false,
        isFullRange: Bool = false
    ) -> NaraUsageSeriesSliceSummary {
        let status = series.costStatus?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        let fullRangePartialKnown = isFullRange && status == "partial"
        var cost = 0.0
        var tokens = 0
        var hasKnownCost = accountHasKnownCost || fullRangePartialKnown
        var hasUnpricedActivity = accountHasUnpriced || fullRangePartialKnown
        let hasDailyResolved = !series.dailyResolvedCostUsd.isEmpty

        if indices.isEmpty {
            return NaraUsageSeriesSliceSummary(costUsd: 0, tokens: 0, isUnpriced: false, isPartial: false, hasKnownCost: false)
        }

        for index in indices {
            let dayTokens = index < series.dailyTokens.count ? max(0, series.dailyTokens[index]) : 0
            let dayRawCost = index < series.dailyCostUsd.count ? series.dailyCostUsd[index] : 0
            tokens += dayTokens
            if hasDailyResolved {
                let resolved = index < series.dailyResolvedCostUsd.count ? series.dailyResolvedCostUsd[index] : nil
                if let resolved {
                    cost += resolved
                    hasKnownCost = true
                } else if dayRawCost > 0 {
                    cost += dayRawCost
                    hasKnownCost = true
                    hasUnpricedActivity = true
                } else if dayTokens > 0 {
                    hasUnpricedActivity = true
                }
            } else {
                cost += dayRawCost
                if dayRawCost > 0 {
                    hasKnownCost = true
                }
            }
        }

        if !hasDailyResolved, (status == "reported" || status == "estimated"), tokens > 0 {
            hasKnownCost = true
        }
        let legacyUnpriced = !hasDailyResolved
            && (status == "unknown" || status == "partial" || series.unpricedTurns > 0)
            && (tokens > 0 || cost > 0)

        let anyUnpriced = hasUnpricedActivity || legacyUnpriced
        let isPartial = anyUnpriced && hasKnownCost
        let isUnpriced = anyUnpriced && !hasKnownCost
        return NaraUsageSeriesSliceSummary(
            costUsd: cost,
            tokens: tokens,
            isUnpriced: isUnpriced,
            isPartial: isPartial,
            hasKnownCost: hasKnownCost
        )
    }
}

public enum NaraUsageCooldown {
    public static func minimumRemainingSeconds(
        summaries: [UsageProviderAccountSummary],
        now: Date
    ) -> Int? {
        guard !summaries.isEmpty else { return nil }
        var minRemaining: TimeInterval?
        for summary in summaries {
            guard let allowedAt = summary.nextFetchAllowedAt, allowedAt > now else {
                return nil
            }
            let remaining = allowedAt.timeIntervalSince(now)
            if let current = minRemaining {
                minRemaining = min(current, remaining)
            } else {
                minRemaining = remaining
            }
        }
        return minRemaining.map { max(1, Int(ceil($0))) }
    }
}

public struct NaraUsageAccountGroup: Identifiable, Equatable, Sendable {
    public let id: String
    public let accountId: String
    public let accountLabel: String
    public let hostLabel: String?
    public let windows: [UsageLimitWindow]
    public let billingInactive: Bool
    public let isStale: Bool
    public let unavailableReason: String?

    public init(
        id: String,
        accountId: String,
        accountLabel: String,
        hostLabel: String? = nil,
        windows: [UsageLimitWindow],
        billingInactive: Bool = false,
        isStale: Bool = false,
        unavailableReason: String? = nil
    ) {
        self.id = id
        self.accountId = accountId
        self.accountLabel = accountLabel
        self.hostLabel = hostLabel
        self.windows = windows
        self.billingInactive = billingInactive
        self.isStale = isStale
        self.unavailableReason = unavailableReason
    }

    public var lowestRemainingPercent: Int? {
        windows.compactMap(\.remainingPercent).min()
    }

    public var latestMeasuredAt: Date? {
        windows.compactMap(\.measuredAt).max()
    }

    public var worstStatus: UsageLimitWindow.Status {
        if windows.contains(where: { $0.status == .limited || $0.remainingPercent == 0 }) {
            return .limited
        }
        if windows.contains(where: { $0.status == .warning }) {
            return .warning
        }
        return .ok
    }
}

public struct NaraUsageProviderGroup: Identifiable, Equatable, Sendable {
    public let id: String
    public let provider: String
    public let displayName: String
    public let accounts: [NaraUsageAccountGroup]
    public let unavailableReason: String?

    public init(
        id: String,
        provider: String,
        displayName: String,
        accounts: [NaraUsageAccountGroup],
        unavailableReason: String? = nil
    ) {
        self.id = id
        self.provider = provider
        self.displayName = displayName
        self.accounts = accounts
        self.unavailableReason = unavailableReason
    }

    public var primaryAccount: NaraUsageAccountGroup? {
        accounts.first
    }

    public var additionalAccounts: [NaraUsageAccountGroup] {
        Array(accounts.dropFirst())
    }
}

public enum NaraUsageGrouping {
    public static func group(
        windows: [UsageLimitWindow],
        summaries: [UsageProviderAccountSummary] = [],
        hostLabel: String? = nil
    ) -> [NaraUsageProviderGroup] {
        var providerOrder: [String] = []
        var providerNames: [String: String] = [:]
        var providerReasons: [String: String] = [:]
        var accountOrderByProvider: [String: [String]] = [:]
        var windowsByKey: [String: [UsageLimitWindow]] = [:]
        var summaryByKey: [String: UsageProviderAccountSummary] = [:]

        func ensureProvider(_ provider: String, displayName: String?) {
            if !providerOrder.contains(provider) {
                providerOrder.append(provider)
            }
            if let displayName, !displayName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
               providerNames[provider] == nil {
                providerNames[provider] = displayName
            }
        }

        func ensureAccount(_ provider: String, accountId: String) {
            var order = accountOrderByProvider[provider] ?? []
            if !order.contains(accountId) {
                order.append(accountId)
                accountOrderByProvider[provider] = order
            }
        }

        for summary in summaries {
            let provider = normalizedProvider(summary.provider, fallbackLabel: summary.displayName)
            let accountId = normalizedAccountId(summary.accountId)
            ensureProvider(provider, displayName: summary.displayName)
            ensureAccount(provider, accountId: accountId)
            let key = "\(provider):\(accountId)"
            if summaryByKey[key] == nil {
                summaryByKey[key] = summary
            }
            if let reason = summary.unavailableReason, !reason.isEmpty, providerReasons[provider] == nil {
                providerReasons[provider] = reason
            }
        }

        for window in windows {
            let provider = normalizedProvider(window.provider, fallbackLabel: window.label)
            let accountId = normalizedAccountId(window.accountId)
            ensureProvider(provider, displayName: window.providerDisplayName)
            ensureAccount(provider, accountId: accountId)
            windowsByKey["\(provider):\(accountId)", default: []].append(window)
        }

        return providerOrder.map { provider in
            let displayName = providerNames[provider] ?? provider.capitalized
            let accountIds = accountOrderByProvider[provider] ?? []
            var accounts: [NaraUsageAccountGroup] = []
            for accountId in accountIds {
                let key = "\(provider):\(accountId)"
                let accountWindows = windowsByKey[key] ?? []
                let summary = summaryByKey[key]
                let billingInactive = accountWindows.contains(where: \.billingInactive)
                    || summary?.unavailableReason?.lowercased() == "billing_inactive"
                    || summary?.state.lowercased() == "billing_inactive"
                let rawAccountLabel = accountWindows.compactMap(\.accountLabel).first
                    ?? summary?.accountLabel
                let accountLabel: String
                if let rawAccountLabel, !rawAccountLabel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    accountLabel = rawAccountLabel
                } else if !isDefaultAccountId(accountId) {
                    accountLabel = accountId
                } else {
                    accountLabel = "내 계정"
                }
                let isStale = accountWindows.contains(where: \.stale)
                    || summary?.validity.lowercased() == "stale"
                accounts.append(
                    NaraUsageAccountGroup(
                        id: key,
                        accountId: accountId,
                        accountLabel: accountLabel,
                        hostLabel: hostLabel,
                        windows: accountWindows,
                        billingInactive: billingInactive,
                        isStale: isStale,
                        unavailableReason: summary?.unavailableReason
                    )
                )
            }
            return NaraUsageProviderGroup(
                id: provider,
                provider: provider,
                displayName: displayName,
                accounts: accounts,
                unavailableReason: accounts.isEmpty ? providerReasons[provider] : nil
            )
        }
    }

    public static func unavailableCopy(for reason: String?) -> String {
        switch reason?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "not_supported":
            return "이 AI는 한도 정보를 제공하지 않아요."
        case "manual_only":
            return "직접 확인하는 한도예요."
        case "auth_failed", "needs_login", "not_connected":
            return "로그인 상태를 확인해야 한도를 볼 수 있어요."
        case "expired":
            return "로그인이 만료돼 한도를 불러오지 못했어요."
        case "billing_inactive":
            return "결제가 중단된 계정이에요."
        default:
            return "아직 확인된 한도 정보가 없어요."
        }
    }

    public static func collapsedUnavailableLabel(for reason: String?) -> String {
        switch reason?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "auth_failed", "needs_login", "not_connected":
            return "로그인 필요"
        case "expired":
            return "로그인 만료"
        case "billing_inactive":
            return "결제 중단"
        case "manual_only":
            return "직접 확인"
        case "not_supported":
            return "지원 안 함"
        default:
            return "아직 몰라요"
        }
    }

    private static func isDefaultAccountId(_ accountId: String) -> Bool {
        let lower = accountId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return lower == "default" || lower.hasPrefix("default:") || lower.hasPrefix("host:")
    }

    private static func normalizedProvider(_ raw: String?, fallbackLabel: String) -> String {
        let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !trimmed.isEmpty {
            return trimmed.lowercased()
        }
        let first = fallbackLabel.split(separator: "·").first?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return first.isEmpty ? "unknown" : first.lowercased()
    }

    private static func normalizedAccountId(_ raw: String?) -> String {
        let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return trimmed.isEmpty ? "default" : trimmed
    }
}

public enum NaraUsageStaleCopy {
    public static func bannerMessage(
        failedHostNames: [String],
        isOffline: Bool
    ) -> String? {
        guard !isOffline else { return nil }
        let names = failedHostNames
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        guard !names.isEmpty else { return nil }
        return "\(names.joined(separator: ", ")) 한도를 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요."
    }
}

public struct NaraUsageFilterOption: Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String

    public init(id: String, label: String) {
        self.id = id
        self.label = label
    }
}

public struct NaraUsageTabs: View {
    @Environment(\.colorScheme) private var colorScheme
    @Binding private var selection: NaraUsageTab
    private let compact: Bool

    public init(selection: Binding<NaraUsageTab>, compact: Bool = false) {
        self._selection = selection
        self.compact = compact
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        HStack(spacing: AgentFlowSpace.u1) {
            tabButton(.limits, palette: palette, isDark: isDark)
                .accessibilityIdentifier("nara-usage-tab-limits")
            tabButton(.tokens, palette: palette, isDark: isDark)
                .accessibilityIdentifier("nara-usage-tab-tokens")
            tabButton(.cost, palette: palette, isDark: isDark)
                .accessibilityIdentifier("nara-usage-tab-cost")
        }
        .padding(compact ? AgentFlowSpace.u0_5 : AgentFlowSpace.u1)
        .frame(minHeight: compact ? AgentFlowComponentSize.controlMd + AgentFlowSpace.u1 : 52)
        .background(Capsule(style: .continuous).fill(palette.lift))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nara-usage-tabs")
    }

    private func tabButton(_ tab: NaraUsageTab, palette: AgentFlowPalette, isDark: Bool) -> some View {
        let isSelected = selection == tab
        return Button {
            selection = tab
        } label: {
            Text(tab.labelKo)
                .font(AgentFlowFont.xxs.weight(isSelected ? .semibold : .medium))
                .foregroundStyle(isSelected ? palette.fg : palette.fg3)
                .lineLimit(1)
                .minimumScaleFactor(0.85)
                .frame(maxWidth: .infinity, minHeight: compact ? AgentFlowComponentSize.controlMd : AgentFlowComponentSize.composerButton)
                .background {
                    if isSelected {
                        Capsule(style: .continuous)
                            .fill(isDark ? palette.s3 : palette.bg)
                            .shadow(
                                color: isDark ? .clear : Color.black.opacity(0.08),
                                radius: 2,
                                x: 0,
                                y: 1
                            )
                    }
                }
                .contentShape(Capsule(style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}

public struct NaraUsageRangeTabs: View {
    @Environment(\.colorScheme) private var colorScheme
    @Binding private var selection: NaraUsageRange

    public init(selection: Binding<NaraUsageRange>) {
        self._selection = selection
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        HStack(spacing: AgentFlowSpace.u1) {
            ForEach(NaraUsageRange.allCases) { range in
                let isSelected = selection == range
                Button {
                    selection = range
                } label: {
                    Text(range.labelKo)
                        .font(AgentFlowFont.xxs.weight(isSelected ? .semibold : .medium))
                        .foregroundStyle(isSelected ? palette.fg : palette.fg3)
                        .padding(.horizontal, AgentFlowSpace.u3)
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                        .background {
                            if isSelected {
                                RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                    .fill(isDark ? palette.s3 : palette.bg)
                            }
                        }
                        .contentShape(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(isSelected ? .isSelected : [])
                .accessibilityIdentifier("nara-usage-range-\(range.rawValue)")
            }
        }
        .padding(AgentFlowSpace.u1)
        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.lift))
    }
}

public struct NaraUsageFilterChips: View {
    @Environment(\.colorScheme) private var colorScheme
    private let hostOptions: [NaraUsageFilterOption]
    private let providerOptions: [NaraUsageFilterOption]
    @Binding private var selectedHostId: String?
    @Binding private var selectedProvider: String?

    public init(
        hostOptions: [NaraUsageFilterOption],
        providerOptions: [NaraUsageFilterOption],
        selectedHostId: Binding<String?>,
        selectedProvider: Binding<String?>
    ) {
        self.hostOptions = hostOptions
        self.providerOptions = providerOptions
        self._selectedHostId = selectedHostId
        self._selectedProvider = selectedProvider
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if !hostOptions.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        chip(
                            title: "전체 컴퓨터",
                            isSelected: selectedHostId == nil,
                            identifier: "nara-usage-filter-host-all"
                        ) {
                            selectedHostId = nil
                        }
                        ForEach(hostOptions) { option in
                            chip(
                                title: option.label,
                                isSelected: selectedHostId == option.id,
                                identifier: "nara-usage-filter-host-\(option.id)"
                            ) {
                                selectedHostId = selectedHostId == option.id ? nil : option.id
                            }
                        }
                    }
                }
            }
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    chip(
                        title: "전체 AI",
                        isSelected: selectedProvider == nil,
                        identifier: "nara-usage-filter-provider-all"
                    ) {
                        selectedProvider = nil
                    }
                    ForEach(providerOptions) { option in
                        chip(
                            title: option.label,
                            isSelected: selectedProvider == option.id,
                            providerId: option.id,
                            identifier: "nara-usage-filter-provider-\(option.id)"
                        ) {
                            selectedProvider = selectedProvider == option.id ? nil : option.id
                        }
                    }
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nara-usage-filter-chips")
    }

    private func chip(
        title: String,
        isSelected: Bool,
        providerId: String? = nil,
        identifier: String,
        action: @escaping () -> Void
    ) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let hasBrandIcon = providerId.flatMap { ProviderBrandResolver.resolve(providerId: $0, displayName: title) } != nil
        return Button(action: action) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                if let providerId, hasBrandIcon {
                    ProviderBrandBadge(
                        providerId: providerId,
                        displayName: title,
                        size: 16,
                        showTile: false
                    )
                }
                Text(verbatim: title)
                    .font(AgentFlowFont.xxs.weight(isSelected ? .semibold : .medium))
                    .foregroundStyle(isSelected ? palette.fg : palette.fg2)
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(minHeight: AgentFlowComponentSize.controlMd)
            .background(
                Capsule(style: .continuous)
                    .fill(isSelected ? palette.sel : palette.lift)
            )
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .accessibilityIdentifier(identifier)
    }
}

public struct NaraUsageProviderBadge: View {
    private let name: String
    private let providerId: String
    private let size: CGFloat
    private let showTile: Bool

    public init(
        name: String,
        providerId: String = "",
        size: CGFloat = AgentFlowComponentSize.iconLg,
        showTile: Bool = true
    ) {
        self.name = name
        self.providerId = providerId
        self.size = size
        self.showTile = showTile
    }

    public var body: some View {
        ProviderBrandBadge(
            providerId: providerId,
            displayName: name,
            size: size,
            showTile: showTile
        )
    }
}

public struct NaraUsageLimitBar: View {
    @Environment(\.colorScheme) private var colorScheme
    private let label: String
    private let remainingPercent: Int
    private let timeRemainingFraction: Double?

    public init(
        label: String,
        remainingPercent: Int,
        timeRemainingFraction: Double?
    ) {
        self.label = label
        self.remainingPercent = min(100, max(0, remainingPercent))
        self.timeRemainingFraction = timeRemainingFraction.map { min(1, max(0, $0)) }
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isOut = remainingPercent == 0
        let remainingFraction = Double(remainingPercent) / 100
        GeometryReader { proxy in
            let width = proxy.size.width
            let barHeight: CGFloat = AgentFlowSpace.u2
            let tickHeight: CGFloat = AgentFlowSpace.u4
            ZStack(alignment: .leading) {
                RoundedRectangle(cornerRadius: barHeight / 2, style: .continuous)
                    .fill(isOut ? palette.failed.opacity(0.22) : palette.s2)
                    .overlay {
                        if !isOut {
                            Canvas { context, size in
                                let step: CGFloat = 5
                                let strokeColor = palette.edge
                                var path = Path()
                                var x: CGFloat = -size.height
                                while x < size.width + size.height {
                                    path.move(to: CGPoint(x: x, y: size.height))
                                    path.addLine(to: CGPoint(x: x + size.height, y: 0))
                                    x += step
                                }
                                context.stroke(path, with: .color(strokeColor), lineWidth: 1.5)
                            }
                            .clipShape(RoundedRectangle(cornerRadius: barHeight / 2, style: .continuous))
                        }
                    }
                    .frame(height: barHeight)

                if !isOut {
                    RoundedRectangle(cornerRadius: barHeight / 2, style: .continuous)
                        .fill(palette.fg2)
                        .frame(width: max(0, width * remainingFraction), height: barHeight)
                }

                if let timeRemainingFraction {
                    let tickX = min(max(1, width * timeRemainingFraction), max(1, width - 1))
                    Capsule(style: .continuous)
                        .fill(palette.fg)
                        .frame(width: 2, height: tickHeight)
                        .padding(AgentFlowSpace.u0_5)
                        .background(
                            Capsule(style: .continuous)
                                .fill(palette.lift)
                        )
                        .position(x: tickX, y: tickHeight / 2)
                }
            }
            .frame(height: tickHeight, alignment: .center)
        }
        .frame(height: AgentFlowSpace.u4)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(accessibilityText)
    }

    private var accessibilityText: String {
        if let timeRemainingFraction {
            return "\(label) 한도는 \(remainingPercent)%, 시간은 \(Int((timeRemainingFraction * 100).rounded()))% 남음"
        }
        return "\(label) 한도는 \(remainingPercent)% 남음"
    }
}

private struct NaraUsageLowBadge: View {
    let palette: AgentFlowPalette

    var body: some View {
        HStack(spacing: AgentFlowSpace.u1) {
            Image(systemName: "exclamationmark.triangle")
                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
            Text("곧 차요")
        }
        .font(AgentFlowFont.xxs.weight(.medium))
        .foregroundStyle(palette.fg2)
    }
}

public struct NaraUsageLimitRow: View {
    @Environment(\.colorScheme) private var colorScheme
    private let window: UsageLimitWindow
    private let warnRemainingPercent: Int
    private let now: Date

    public init(
        window: UsageLimitWindow,
        warnRemainingPercent: Int,
        now: Date = Date()
    ) {
        self.window = window
        self.warnRemainingPercent = warnRemainingPercent
        self.now = now
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let rawLabel = window.rawLabel?.trimmingCharacters(in: .whitespacesAndNewlines)
        let displayLabel: String = {
            guard let rawLabel, !rawLabel.isEmpty else { return window.label }
            if rawLabel.caseInsensitiveCompare("Weekly") == .orderedSame {
                return "이번 주"
            }
            return rawLabel
        }()
        let remaining = window.remainingPercent
        let isOut = window.status == .limited || remaining == 0
        let isLow = !isOut && (
            window.status == .warning
                || NaraUsagePaceMath.isLowWarning(
                    remainingPercent: remaining,
                    warnRemainingPercent: warnRemainingPercent
                )
        )
        let timeFraction = NaraUsagePaceMath.timeRemainingFraction(
            resetsAt: window.resetsAt,
            windowMinutes: window.windowMinutes,
            now: now
        )
        let pace = NaraUsagePaceMath.pace(
            remainingPercent: remaining,
            resetsAt: window.resetsAt,
            windowMinutes: window.windowMinutes,
            now: now
        )

        let valueText = remaining.map { "\($0)% 남음" } ?? (isOut ? "한도 도달" : "아직 몰라요")
        let valueColor: Color = isOut ? palette.failed : (remaining == nil ? palette.fg3 : palette.fg)

        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                    Text(verbatim: displayLabel)
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: false)
                    Spacer(minLength: AgentFlowSpace.u1)
                    if isLow {
                        NaraUsageLowBadge(palette: palette)
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                    Text(valueText)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(valueColor)
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: false)
                }
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(verbatim: displayLabel)
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.fg)
                        .multilineTextAlignment(.leading)
                        .lineLimit(2)
                        .truncationMode(.tail)
                        .fixedSize(horizontal: false, vertical: true)
                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                        if isLow {
                            NaraUsageLowBadge(palette: palette)
                        }
                        Text(valueText)
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .monospacedDigit()
                            .foregroundStyle(valueColor)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            if let remaining {
                NaraUsageLimitBar(
                    label: displayLabel,
                    remainingPercent: remaining,
                    timeRemainingFraction: timeFraction
                )
            }

            if let resetsAt = window.resetsAt, resetsAt > now {
                HStack(spacing: AgentFlowSpace.u2) {
                    Text(verbatim: DurationCopy.untilReset(resetsAt, now: now))
                        .font(AgentFlowFont.xxs)
                        .monospacedDigit()
                        .foregroundStyle(palette.fg3)
                    Spacer(minLength: AgentFlowSpace.u1)
                    if let pace {
                        Text(pace.labelKo)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                }
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("nara-usage-limit-\(window.id)")
    }
}

public struct NaraUsageAccountAccordionRow: View {
    @Environment(\.colorScheme) private var colorScheme
    private let account: NaraUsageAccountGroup
    private let warnRemainingPercent: Int
    private let isExpanded: Bool
    private let onToggle: () -> Void

    public init(
        account: NaraUsageAccountGroup,
        warnRemainingPercent: Int,
        isExpanded: Bool,
        onToggle: @escaping () -> Void
    ) {
        self.account = account
        self.warnRemainingPercent = warnRemainingPercent
        self.isExpanded = isExpanded
        self.onToggle = onToggle
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let lowest = account.lowestRemainingPercent
        let worstStatus = account.worstStatus
        let isOut = worstStatus == .limited || lowest == 0
        let isLow = !isOut && (
            worstStatus == .warning
                || NaraUsagePaceMath.isLowWarning(
                    remainingPercent: lowest,
                    warnRemainingPercent: warnRemainingPercent
                )
        )
        let isUnavailableEmpty = account.windows.isEmpty && !account.billingInactive
        Button(action: onToggle) {
            HStack(alignment: .center, spacing: AgentFlowSpace.u2) {
                if isExpanded {
                    accountHeaderStack(palette: palette, isUnavailableEmpty: isUnavailableEmpty, singleLine: false)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    ViewThatFits(in: .horizontal) {
                        HStack(alignment: .center, spacing: AgentFlowSpace.u2) {
                            accountHeaderStack(palette: palette, isUnavailableEmpty: isUnavailableEmpty, singleLine: true)
                            Spacer(minLength: AgentFlowSpace.u1)
                            HStack(spacing: AgentFlowSpace.u1_5) {
                                collapsedStatusViews(
                                    palette: palette,
                                    lowest: lowest,
                                    isOut: isOut,
                                    isLow: isLow,
                                    isUnavailableEmpty: isUnavailableEmpty,
                                    allowWrap: false
                                )
                            }
                        }
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            accountHeaderStack(palette: palette, isUnavailableEmpty: isUnavailableEmpty, singleLine: false)
                            AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                                collapsedStatusViews(
                                    palette: palette,
                                    lowest: lowest,
                                    isOut: isOut,
                                    isLow: isLow,
                                    isUnavailableEmpty: isUnavailableEmpty,
                                    allowWrap: true
                                )
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                Image(systemName: "chevron.down")
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                    .foregroundStyle(palette.fg4)
                    .rotationEffect(.degrees(isExpanded ? 180 : 0))
            }
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(.isButton)
        .accessibilityValue(isExpanded ? "펼쳐짐" : "접힘")
        .accessibilityIdentifier("nara-usage-account-toggle-\(account.id)")
    }

    @ViewBuilder
    private func accountHeaderStack(
        palette: AgentFlowPalette,
        isUnavailableEmpty: Bool,
        singleLine: Bool
    ) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(verbatim: account.accountLabel)
                .font(AgentFlowFont.ui.weight(.medium))
                .foregroundStyle(palette.fg)
                .multilineTextAlignment(.leading)
                .lineLimit(singleLine ? 1 : 2)
                .truncationMode(.tail)
                .fixedSize(horizontal: singleLine, vertical: !singleLine)
            if let hostLabel = account.hostLabel, !hostLabel.isEmpty {
                Text(verbatim: hostLabel)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .multilineTextAlignment(.leading)
                    .lineLimit(singleLine ? 1 : 2)
                    .truncationMode(.tail)
                    .fixedSize(horizontal: singleLine, vertical: !singleLine)
            }
            if !isExpanded && isUnavailableEmpty {
                Text(verbatim: NaraUsageGrouping.unavailableCopy(for: account.unavailableReason))
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(singleLine ? 1 : 2)
                    .fixedSize(horizontal: singleLine, vertical: !singleLine)
            }
        }
    }

    @ViewBuilder
    private func collapsedStatusViews(
        palette: AgentFlowPalette,
        lowest: Int?,
        isOut: Bool,
        isLow: Bool,
        isUnavailableEmpty: Bool,
        allowWrap: Bool
    ) -> some View {
        let single = !allowWrap
        if account.billingInactive {
            Text("결제 중단")
                .font(AgentFlowFont.xxs.weight(.medium))
                .foregroundStyle(palette.fg2)
                .lineLimit(single ? 1 : nil)
                .fixedSize(horizontal: single, vertical: false)
        } else if let lowest {
            if isOut {
                Text("한도 도달")
                    .font(AgentFlowFont.xxs.weight(.medium))
                    .foregroundStyle(palette.failed)
                    .lineLimit(single ? 1 : nil)
                    .fixedSize(horizontal: single, vertical: false)
            } else if isLow {
                NaraUsageLowBadge(palette: palette)
                    .lineLimit(single ? 1 : nil)
                    .fixedSize(horizontal: single, vertical: false)
            }
            Text("\(lowest)% 남음")
                .font(AgentFlowFont.xxs)
                .monospacedDigit()
                .foregroundStyle(isOut ? palette.failed : palette.fg3)
                .lineLimit(single ? 1 : nil)
                .fixedSize(horizontal: single, vertical: false)
        } else if isOut {
            Text("한도 도달")
                .font(AgentFlowFont.xxs.weight(.medium))
                .foregroundStyle(palette.failed)
                .lineLimit(single ? 1 : nil)
                .fixedSize(horizontal: single, vertical: false)
        } else if isLow {
            NaraUsageLowBadge(palette: palette)
                .lineLimit(single ? 1 : nil)
                .fixedSize(horizontal: single, vertical: false)
        } else if isUnavailableEmpty {
            Text(verbatim: NaraUsageGrouping.collapsedUnavailableLabel(for: account.unavailableReason))
                .font(AgentFlowFont.xxs.weight(.medium))
                .foregroundStyle(palette.fg3)
                .lineLimit(single ? 1 : nil)
                .fixedSize(horizontal: single, vertical: false)
        } else {
            Text("아직 몰라요")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .lineLimit(single ? 1 : nil)
                .fixedSize(horizontal: single, vertical: false)
        }
    }
}

public struct NaraUsageProviderCard<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let providerId: String
    private let providerName: String
    private let content: Content

    public init(
        providerId: String = "",
        providerName: String,
        @ViewBuilder content: () -> Content
    ) {
        self.providerId = providerId
        self.providerName = providerName
        self.content = content()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(spacing: AgentFlowSpace.u2) {
                NaraUsageProviderBadge(name: providerName, providerId: providerId, size: AgentFlowComponentSize.iconLg, showTile: false)
                Text(verbatim: providerName)
                    .font(.system(size: AgentFlowLegacySpace.v15, weight: .medium))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                Spacer(minLength: 0)
            }
            content
        }
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.top, AgentFlowSpace.u4)
        .padding(.bottom, AgentFlowSpace.u5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.lift))
    }
}

public struct NaraUsageGroupModeBar: View {
    @Environment(\.colorScheme) private var colorScheme
    @Binding private var selection: NaraUsageGroupMode
    private let isRefreshing: Bool
    private let canRefresh: Bool
    private let onRefresh: (() -> Void)?

    public init(
        selection: Binding<NaraUsageGroupMode>,
        isRefreshing: Bool = false,
        canRefresh: Bool = true,
        onRefresh: (() -> Void)? = nil
    ) {
        self._selection = selection
        self.isRefreshing = isRefreshing
        self.canRefresh = canRefresh
        self.onRefresh = onRefresh
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: AgentFlowSpace.u4) {
            ForEach(NaraUsageGroupMode.allCases) { mode in
                let isSelected = selection == mode
                Button {
                    selection = mode
                } label: {
                    VStack(spacing: AgentFlowSpace.u1_5) {
                        Text(mode.labelKo)
                            .font(AgentFlowFont.ui.weight(isSelected ? .semibold : .regular))
                            .foregroundStyle(isSelected ? palette.fg : palette.fg3)
                        Rectangle()
                            .fill(isSelected ? palette.fg : Color.clear)
                            .frame(height: 2)
                    }
                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(isSelected ? .isSelected : [])
                .accessibilityIdentifier("nara-usage-group-\(mode.rawValue)")
            }
            Spacer(minLength: 0)
            if let onRefresh {
                Button(action: onRefresh) {
                    if isRefreshing {
                        ProgressView()
                            .controlSize(.small)
                            .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                    } else {
                        Image(systemName: "arrow.clockwise")
                            .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                            .foregroundStyle(canRefresh ? palette.fg2 : palette.fg4)
                            .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                    }
                }
                .buttonStyle(.plain)
                .disabled(!canRefresh || isRefreshing)
                .accessibilityLabel("새로고침")
                .accessibilityIdentifier("nara-usage-inline-refresh")
            }
        }
        .overlay(alignment: .bottom) {
            Rectangle()
                .fill(palette.line)
                .frame(height: AgentFlowBorder.hairline)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nara-usage-group-mode-bar")
    }
}

public struct NaraUsageAccountCard<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let providerId: String
    private let providerName: String
    private let accountLabel: String
    private let content: Content

    public init(
        providerId: String,
        providerName: String,
        accountLabel: String,
        @ViewBuilder content: () -> Content
    ) {
        self.providerId = providerId
        self.providerName = providerName
        self.accountLabel = accountLabel
        self.content = content()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(spacing: AgentFlowSpace.u2) {
                NaraUsageProviderBadge(name: providerName, providerId: providerId, size: AgentFlowComponentSize.iconLg, showTile: false)
                Text(verbatim: accountLabel)
                    .font(.system(size: AgentFlowLegacySpace.v15, weight: .semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: AgentFlowSpace.u1)
                Text(verbatim: providerName)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(1)
            }
            content
        }
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.top, AgentFlowSpace.u4)
        .padding(.bottom, AgentFlowSpace.u5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.lift))
    }
}

public struct NaraUsageStaleBanner: View {
    @Environment(\.colorScheme) private var colorScheme
    private let message: String

    public init(message: String) {
        self.message = message
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
            Image(systemName: "exclamationmark.triangle")
                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                .padding(.top, AgentFlowSpace.u0_5)
            Text(verbatim: message)
                .font(AgentFlowFont.xxs)
                .fixedSize(horizontal: false, vertical: true)
        }
        .foregroundStyle(palette.amb)
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.vertical, AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.ambs))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("nara-usage-stale-banner")
    }
}

public struct NaraUsageDailyBars: View {
    @Environment(\.colorScheme) private var colorScheme
    private let values: [Double]
    private let firstLabel: String?
    private let lastLabel: String?
    private let caption: String?

    public init(
        values: [Double],
        firstLabel: String?,
        lastLabel: String?,
        caption: String? = nil
    ) {
        self.values = values
        self.firstLabel = firstLabel
        self.lastLabel = lastLabel
        self.caption = caption
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let maxValue = max(values.max() ?? 0, 0.0001)
        let maxHeight: CGFloat = 72
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            HStack(alignment: .bottom, spacing: AgentFlowSpace.u0_5) {
                ForEach(Array(values.enumerated()), id: \.offset) { _, value in
                    RoundedRectangle(cornerRadius: AgentFlowRadius.xs, style: .continuous)
                        .fill(palette.fg4)
                        .frame(
                            maxWidth: .infinity,
                            minHeight: 2,
                            maxHeight: max(2, maxHeight * value / maxValue)
                        )
                }
            }
            .frame(height: maxHeight, alignment: .bottom)
            .accessibilityHidden(true)

            if firstLabel != nil || lastLabel != nil {
                HStack {
                    Text(verbatim: firstLabel ?? "")
                        .font(AgentFlowFont.xxxs)
                        .monospacedDigit()
                        .foregroundStyle(palette.fg3)
                    Spacer(minLength: 0)
                    Text(verbatim: lastLabel ?? "")
                        .font(AgentFlowFont.xxxs)
                        .monospacedDigit()
                        .foregroundStyle(palette.fg3)
                }
            }

            if let caption, !caption.isEmpty {
                Text(verbatim: caption)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
        }
    }
}

public struct NaraUsageBreakdownCard: View {
    @Environment(\.colorScheme) private var colorScheme
    private let providerId: String
    private let providerName: String
    private let totalLabel: String
    private let shareFraction: Double?
    private let rows: [(label: String, value: String)]
    private let showsBadge: Bool

    public init(
        providerId: String = "",
        providerName: String,
        totalLabel: String,
        shareFraction: Double? = nil,
        rows: [(label: String, value: String)] = [],
        showsBadge: Bool = true
    ) {
        self.providerId = providerId
        self.providerName = providerName
        self.totalLabel = totalLabel
        self.shareFraction = shareFraction
        self.rows = rows
        self.showsBadge = showsBadge
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                if showsBadge {
                    NaraUsageProviderBadge(name: providerName, providerId: providerId)
                }
                Text(verbatim: providerName)
                    .font(AgentFlowFont.ui.weight(.medium))
                    .foregroundStyle(palette.fg2)
                    .lineLimit(1)
                Spacer(minLength: 0)
            }
            Text(verbatim: totalLabel)
                .font(AgentFlowFont.h2)
                .monospacedDigit()
                .foregroundStyle(palette.fg)
            if let shareFraction {
                let clamped = min(1, max(0, shareFraction))
                GeometryReader { proxy in
                    ZStack(alignment: .leading) {
                        Capsule(style: .continuous)
                            .fill(palette.s3)
                        Capsule(style: .continuous)
                            .fill(palette.fg2)
                            .frame(width: proxy.size.width * clamped)
                    }
                }
                .frame(height: 4)
            }
            if !rows.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                        HStack(spacing: AgentFlowSpace.u2) {
                            Text(verbatim: row.label)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                                .lineLimit(1)
                                .truncationMode(.middle)
                            Spacer(minLength: AgentFlowSpace.u2)
                            Text(verbatim: row.value)
                                .font(AgentFlowFont.xxs)
                                .monospacedDigit()
                                .foregroundStyle(palette.fg2)
                        }
                    }
                }
                .padding(.top, AgentFlowSpace.u1)
            }
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.lift))
    }
}
