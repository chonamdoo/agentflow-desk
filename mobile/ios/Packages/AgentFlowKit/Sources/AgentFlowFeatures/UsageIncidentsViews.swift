import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

/// 사용량 — 읽기 전용. Figures come straight from the Desk usage endpoints.
public struct UsageView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let store: UsageStore
    private let connection: ConnectionStore?

    public init(store: UsageStore, connection: ConnectionStore? = nil) {
        self.store = store
        self.connection = connection
    }

    public static func limitLoadState(
        window: UsageLimitWindow,
        isStale: Bool = false,
        hasLoadError: Bool = false
    ) -> NaraLoadState {
        NaraLoadState.forUsageValue(
            hasValue: window.usedPercent != nil,
            isLoading: false,
            isStale: isStale,
            hasLoadError: hasLoadError
        )
    }

    public static func budgetLoadState(
        budget: UsageBudgetRow,
        isStale: Bool = false,
        hasLoadError: Bool = false
    ) -> NaraLoadState {
        NaraLoadState.forUsageValue(
            hasValue: budget.limitUsd.isFinite && budget.spentUsd.isFinite,
            isLoading: false,
            isStale: isStale,
            hasLoadError: hasLoadError
        )
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = store.state
        let overviewState = NaraLoadState.forUsageValue(
            hasValue: state.overview != nil,
            isLoading: state.isLoading,
            isStale: state.overview != nil && state.errorMessage != nil,
            hasLoadError: state.errorMessage != nil
        )
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if let error = state.errorMessage {
                    NaraNote(
                        message: "사용량을 불러오지 못했습니다",
                        reason: error,
                        tone: state.overview != nil ? .offline : .failed,
                        actionTitle: NaraCopy.retryAction,
                        actionIdentifier: "usage-retry-button",
                        onAction: { store.send(.load) }
                    )
                }
                if let usage = state.overview {
                    Text(Self.rangeLabel(usage))
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                    NaraNum(
                        label: "API 환산 비용",
                        value: usage.costLabel,
                        unit: usage.billedBySubscription ? "구독 로그인" : nil,
                        comparison: usage.unpricedTurns == 0 ? "\(UsageFormat.usd(usage.averagePerDayUsd))/일" : nil,
                        sampledAt: overviewState == .offline ? "이전 값 표시 중" : nil,
                        failed: overviewState.isFailed
                    )
                    if usage.billedBySubscription {
                        NaraNote(
                            message: "구독 로그인 기준 환산액",
                            reason: "이 금액은 같은 작업을 API 크레딧으로 돌렸을 때의 값이지 청구액이 아닙니다.",
                            tone: .neutral
                        )
                    }

                    SectionHeading(text: "지난 \(usage.dailyUsd.count)일")
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        chart(usage, palette: palette)
                        HStack {
                            Text(usage.dailyLabels.first ?? "").font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
                            Spacer(minLength: 0)
                            Text(usage.dailyLabels.last ?? "").font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
                        }
                    }
                    .padding(AgentFlowSpace.u4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()

                    SectionHeading(text: "구독 한도")
                    if usage.limits.isEmpty {
                        NaraNote(message: "한도 정보가 없습니다", reason: "관측된 프로바이더 한도가 없습니다.", tone: .neutral)
                    }
                    ForEach(usage.limits) { window in
                        let presentation = Self.limitPresentation(for: window)
                        let windowLoadState = Self.limitLoadState(
                            window: window,
                            isStale: overviewState == .offline,
                            hasLoadError: false
                        )
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                            HStack(spacing: AgentFlowSpace.u2) {
                                Text(verbatim: window.label)
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                Spacer(minLength: 0)
                                StatusPill(
                                    text: Self.limitStatusLabel(for: window),
                                    tone: Self.limitStatusTone(for: window)
                                )
                            }
                            ResetCountdown(window.resetsAt) { resetLabel, now in
                                NaraNum(
                                    label: "남은 한도",
                                    value: presentation.trailing,
                                    comparison: resetLabel,
                                    ratio: presentation.fraction,
                                    sampledAt: Self.limitMeasuredLabel(
                                        window.measuredAt,
                                        isStale: windowLoadState == .offline,
                                        now: now
                                    ),
                                    failed: windowLoadState.isFailed,
                                    isAtLimit: Self.isWindowAtLimit(window)
                                )
                            }
                            .accessibilityElement(children: .contain)
                            .accessibilityIdentifier("usage-limit-\(window.id)")
                        }
                    }

                    SectionHeading(text: "예산 알림")
                    if usage.budgets.isEmpty {
                        NaraNote(message: "예산이 없습니다", reason: "예산은 데스크톱에서 설정합니다.", tone: .neutral)
                    }
                    ForEach(usage.budgets) { budget in
                        let budgetLoadState = Self.budgetLoadState(
                            budget: budget,
                            isStale: overviewState == .offline,
                            hasLoadError: false
                        )
                        let budgetPresentation = Self.budgetPresentation(for: budget)
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                            HStack(spacing: AgentFlowSpace.u2) {
                                Text(verbatim: budget.scopeName)
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                Spacer(minLength: 0)
                                StatusPill(
                                    text: budget.state.labelKo,
                                    tone: Self.budgetStatusTone(budget.state)
                                )
                            }
                            NaraNum(
                                label: budget.periodLabelKo,
                                value: UsageFormat.usd(budget.spentUsd),
                                unit: "/ \(UsageFormat.usd(budget.limitUsd))",
                                comparison: budgetPresentation.comparison,
                                ratio: budgetPresentation.remainingFraction,
                                sampledAt: budgetLoadState == .offline ? "이전 값 표시 중" : nil,
                                failed: budgetLoadState.isFailed,
                                isAtLimit: budgetPresentation.isAtLimit
                            )
                        }
                    }
                } else if overviewState == .failed {
                    NaraNum(label: "API 환산 비용", value: nil, failed: true)
                } else if state.isLoading {
                    ProgressView().frame(maxWidth: .infinity)
                }
                if let connection {
                    UsageSettingsSectionView(connection: connection)
                        .id(DirectoryScope(connection.state))
                } else {
                    NaraNote(
                        message: "모바일에서는 읽기만 합니다",
                        reason: "예산을 더하거나 고치는 것, 가격표를 바꾸는 것, CSV를 받는 것은 데스크톱에서만 됩니다.",
                        tone: .neutral
                    )
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .refreshable { store.send(.load) }
        .screenBackground(palette)
        .navigationTitle("사용량")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.large)
        #endif
    }

    /// "11월 7 – 12월 6 · UTC" from the report's `YYYY-MM-DD` range.
    private static func rangeLabel(_ usage: UsageOverview) -> String {
        func part(_ raw: String) -> String {
            let pieces = raw.split(separator: "-")
            guard pieces.count == 3, let month = Int(pieces[1]), let day = Int(pieces[2]) else { return raw }
            return "\(month)월 \(day)"
        }
        return "\(part(usage.rangeFrom)) – \(part(usage.rangeTo)) · \(usage.timezone)"
    }

    private func chart(_ usage: UsageOverview, palette: AgentFlowPalette) -> some View {
        let maxValue = max(usage.dailyUsd.max() ?? 0, 0.0001)
        let maxBarHeight = AgentFlowComponentSize.controlLg * 2
        return HStack(alignment: .bottom, spacing: AgentFlowSpace.u1) {
            ForEach(Array(usage.dailyUsd.enumerated()), id: \.offset) { _, value in
                RoundedRectangle(cornerRadius: AgentFlowRadius.sm)
                    .fill(palette.fg2)
                    .frame(height: max(AgentFlowSpace.u0_5, maxBarHeight * value / maxValue))
            }
        }
        .frame(height: maxBarHeight, alignment: .bottom)
        .accessibilityHidden(true)
    }

    public static func limitStatusLabel(for window: UsageLimitWindow) -> String {
        guard window.usedPercent != nil else { return "미확인" }
        return limitStatusLabel(window.status)
    }

    public static func isWindowAtLimit(_ window: UsageLimitWindow) -> Bool {
        window.remainingPercent == 0
    }

    public static func limitStatusTone(for window: UsageLimitWindow) -> StatusTone {
        isWindowAtLimit(window) ? .failed : .idle
    }

    public static func limitStatusLabel(_ status: UsageLimitWindow.Status) -> String {
        switch status {
        case .ok: return "정상"
        case .warning: return "주의"
        case .limited: return "한도 도달"
        }
    }

    public static func limitStatusTone(_ status: UsageLimitWindow.Status) -> StatusTone {
        status == .limited ? .failed : .idle
    }

    public static func budgetStatusTone(_ state: UsageBudgetRow.State) -> StatusTone {
        state == .exceeded ? .failed : .idle
    }

    nonisolated struct BudgetPresentation: Equatable, Sendable {
        let comparison: String
        let remainingFraction: Double
        let isAtLimit: Bool
    }

    nonisolated static func budgetPresentation(for budget: UsageBudgetRow) -> BudgetPresentation {
        let remainingFraction = max(0, 1 - budget.fraction)
        let remainingUsd = max(0, budget.limitUsd - budget.spentUsd)
        let isAtLimit = budget.state == .exceeded || (budget.limitUsd > 0 && remainingFraction <= 0)
        return BudgetPresentation(
            comparison: "\(UsageFormat.usd(remainingUsd)) 남음 · \(budget.state.labelKo)",
            remainingFraction: remainingFraction,
            isAtLimit: isAtLimit
        )
    }

    nonisolated struct LimitPresentation: Equatable, Sendable {
        let trailing: String
        let fraction: Double?
        let isNeutral: Bool
    }

    nonisolated static func limitPresentation(for window: UsageLimitWindow) -> LimitPresentation {
        guard let remaining = window.remainingPercent else {
            return LimitPresentation(trailing: "미확인", fraction: nil, isNeutral: true)
        }
        return LimitPresentation(
            trailing: "\(remaining)% 남음",
            fraction: Double(remaining) / 100,
            isNeutral: false
        )
    }

    nonisolated private static func measuredClock(_ measuredAt: Date, now: Date) -> String {
        let clock = BoardCard.clock(measuredAt)
        guard !Calendar.current.isDate(measuredAt, inSameDayAs: now) else { return clock }
        let day = Calendar.current.dateComponents([.month, .day], from: measuredAt)
        return "\(day.month ?? 0)월 \(day.day ?? 0)일 \(clock)"
    }

    nonisolated static func limitMeasuredLabel(_ measuredAt: Date?, isStale: Bool, now: Date) -> String? {
        let parts = [
            isStale ? "이전 값 표시 중" : nil,
            measuredAt.map { "\(measuredClock($0, now: now))에 잼" }
        ].compactMap { $0 }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }
}

/// 장애 접수: drafts from the incident intake. Approval and public sending stay on the desktop.
public struct IncidentsView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let store: IncidentsStore

    public init(store: IncidentsStore) {
        self.store = store
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = store.state
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if let error = state.errorMessage {
                    NaraNote(
                        message: "장애 초안을 불러오지 못했습니다",
                        reason: error,
                        tone: .failed,
                        actionTitle: NaraCopy.retryAction,
                        onAction: { store.send(.load) }
                    )
                }
                if let overview = state.overview {
                    Text("공유 초안 \(overview.sharedDrafts.count) · 민감 \(overview.privateDrafts.count)")
                        .font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
                    if !overview.publishSupported {
                        NaraNote(
                            message: "외부 전송이 꺼져 있습니다",
                            reason: "이 기기에서는 초안 확인과 저장소 지정만 할 수 있습니다. 승인과 외부 공개는 데스크톱에서 하세요.",
                            tone: .neutral
                        )
                    } else {
                        NaraNote(
                            message: "이 기기에서는 초안을 읽을 수만 있습니다",
                            reason: "승인과 공용 발송은 데스크톱에서만 됩니다.",
                            tone: .neutral
                        )
                    }
                    SectionHeading(text: "공유 가능 초안")
                    if overview.sharedDrafts.isEmpty {
                        NaraNote(message: "공유 가능 초안이 없습니다", reason: "접수된 장애 초안이 생기면 여기에 나옵니다.", tone: .neutral)
                    }
                    ForEach(overview.sharedDrafts) { draft in draftRow(draft, palette: palette) }
                    SectionHeading(text: "민감 · 비공개")
                    if overview.privateDrafts.isEmpty {
                        NaraNote(message: "비공개 초안이 없습니다", reason: "민감 정보가 포함된 초안은 자동으로 분리됩니다.", tone: .neutral)
                    }
                    ForEach(overview.privateDrafts) { draft in draftRow(draft, palette: palette) }
                    SectionHeading(text: "미관측 / 환경 오류")
                    HStack(spacing: AgentFlowSpace.u2) {
                        NaraNum(label: "미관측(unobserved)", value: "\(overview.unobservedCount)", unit: "건")
                        NaraNum(label: "환경 오류", value: "\(overview.envOnlyCount)", unit: "건")
                    }
                } else if state.isLoading {
                    ProgressView().frame(maxWidth: .infinity)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .refreshable { store.send(.load) }
        .screenBackground(palette)
        .navigationTitle("장애 접수")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.large)
        #endif
    }

    private func draftRow(_ draft: IncidentDraftRow, palette: AgentFlowPalette) -> some View {
        IncidentDraftCardView(draft: draft, palette: palette)
    }
}

private struct IncidentDraftCardView: View {
    let draft: IncidentDraftRow
    let palette: AgentFlowPalette
    @State private var diagnosticsExpanded = false

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            NaraHist(
                timestamp: "발생 \(draft.occurrenceCount)건",
                change: draft.ownerRepoLabel,
                author: draft.linkedIssue ?? draft.statusLabelKo,
                nonRevertibleReason: draft.isPrivate ? "전송 차단 · 데스크톱에서 관리" : "승인·발송은 데스크톱에서 관리"
            )
            DisclosureGroup(isExpanded: $diagnosticsExpanded) {
                VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v3) {
                    Text("초안 ID: \(draft.id)")
                        .font(AgentFlowFont.monoSmall)
                        .foregroundStyle(palette.fg2)
                    Text("\(draft.contractId) · \(draft.reasonCode)")
                        .font(AgentFlowFont.monoSmall)
                        .foregroundStyle(palette.fg3)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, AgentFlowSpace.u1)
            } label: {
                Text(UserFacingCopy.diagnosticsSectionTitle)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
            }
            .tint(palette.fg3)
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }
}
