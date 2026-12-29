import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

/// 사용량 — 읽기 전용. Figures come straight from the Desk usage endpoints.
public struct UsageView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let store: UsageStore
    private let connection: ConnectionStore?
    private let isOnline: Bool
    private let hasShellConnectionBanner: Bool
    private let onPair: (() -> Void)?
    private let onRetryConnection: (() -> Void)?
    @State private var selectedTab: NaraUsageTab = .limits
    @State private var selectedRange: NaraUsageRange = .week
    @State private var selectedHostId: String?
    @State private var selectedProvider: String?

    public init(
        store: UsageStore,
        connection: ConnectionStore? = nil,
        isOnline: Bool = true,
        hasShellConnectionBanner: Bool = false,
        onPair: (() -> Void)? = nil,
        onRetryConnection: (() -> Void)? = nil
    ) {
        self.store = store
        self.connection = connection
        self.isOnline = isOnline
        self.hasShellConnectionBanner = hasShellConnectionBanner
        self.onPair = onPair
        self.onRetryConnection = onRetryConnection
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
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                NaraUsageContentView(
                    store: store,
                    connection: connection,
                    isOnline: isOnline,
                    selectedTab: $selectedTab,
                    selectedRange: $selectedRange,
                    selectedHostId: $selectedHostId,
                    selectedProvider: $selectedProvider,
                    showsEmbeddedTabBar: true,
                    hasShellConnectionBanner: hasShellConnectionBanner,
                    onPair: onPair,
                    onReconnect: onPair,
                    onRetryConnection: onRetryConnection
                )
                if let usage = store.state.overview {
                    let isStale = store.state.errorMessage != nil
                    SectionHeading(text: "예산 알림")
                    if usage.budgets.isEmpty {
                        NaraNote(message: "예산이 없습니다", reason: "예산은 데스크톱에서 설정합니다.", tone: .neutral)
                    }
                    ForEach(usage.budgets) { budget in
                        let budgetLoadState = Self.budgetLoadState(
                            budget: budget,
                            isStale: isStale,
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
                }
                if let connection {
                    UsageSettingsSectionView(
                        connection: connection,
                        hasShellConnectionBanner: hasShellConnectionBanner
                    )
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
