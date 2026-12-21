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

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = store.state
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if let error = state.errorMessage {
                    RefusalNoticeBanner(title: "사용량을 불러오지 못했습니다", detail: error)
                }
                if let usage = state.overview {
                    Text(Self.rangeLabel(usage))
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                        Text("API 환산 비용")
                            .font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
                        Text(usage.costLabel)
                            .font(AgentFlowFont.display).foregroundStyle(palette.fg)
                        if usage.unpricedTurns == 0 {
                            Text("\(UsageFormat.usd(usage.averagePerDayUsd))/일" + (usage.billedBySubscription ? " · 구독 로그인" : ""))
                                .font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg2)
                        }
                        if usage.billedBySubscription {
                            Text("구독 로그인이라 이 금액은 같은 작업을 API 크레딧으로 돌렸을 때의 값이지 청구액이 아닙니다.")
                                .font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
                                .fixedSize(horizontal: false, vertical: true)
                                .padding(.top, AgentFlowSpace.u1)
                        }
                    }
                    .padding(AgentFlowSpace.u4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()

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
                        EmptyStateCard(title: "한도 정보가 없습니다", detail: "관측된 프로바이더 한도가 없습니다.")
                    }
                    ForEach(usage.limits) { window in
                        let presentation = Self.limitPresentation(for: window)
                        row(
                            title: window.label,
                            trailing: presentation.trailing,
                            trailingColor: presentation.isNeutral
                                ? palette.fg3
                                : limitColor(window.status, palette: palette, text: true),
                            barColor: limitColor(window.status, palette: palette, text: false),
                            fraction: presentation.fraction,
                            caption: window.resetsAt.map { "재개 \(BoardCard.clock($0))" },
                            palette: palette
                        )
                    }

                    SectionHeading(text: "예산 알림")
                    if usage.budgets.isEmpty {
                        EmptyStateCard(title: "예산이 없습니다", detail: "예산은 데스크톱에서 설정합니다.")
                    }
                    ForEach(usage.budgets) { budget in
                        row(
                            title: budget.scopeName,
                            trailing: "\(UsageFormat.usd(budget.spentUsd)) / \(UsageFormat.usd(budget.limitUsd))",
                            trailingColor: budgetColor(budget.state, palette: palette, text: true),
                            barColor: budgetColor(budget.state, palette: palette, text: false),
                            fraction: budget.fraction,
                            caption: "\(budget.periodLabelKo) · \(budget.state.labelKo)",
                            palette: palette
                        )
                    }
                } else if state.isLoading {
                    ProgressView().frame(maxWidth: .infinity)
                }
                if let connection {
                    UsageSettingsSectionView(connection: connection)
                        .id(DirectoryScope(connection.state))
                } else {
                    InlineNotice(
                        tone: .failed,
                        icon: "lock",
                        title: "모바일에서는 읽기만 합니다",
                        detail: "예산을 더하거나 고치는 것, 가격표를 바꾸는 것, CSV를 받는 것은 데스크톱에서만 됩니다."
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
        return HStack(alignment: .bottom, spacing: AgentFlowSpace.u1) {
            ForEach(Array(usage.dailyUsd.enumerated()), id: \.offset) { _, value in
                RoundedRectangle(cornerRadius: AgentFlowLegacyRadius.v3)
                    .fill(palette.running)
                    .frame(height: max(2, 100 * value / maxValue))
            }
        }
        .frame(height: 104, alignment: .bottom)
        .accessibilityHidden(true)
    }

    private func limitColor(_ status: UsageLimitWindow.Status, palette: AgentFlowPalette, text: Bool) -> Color {
        switch status {
        case .ok: return text ? palette.fg3 : palette.done
        case .warning: return palette.badgeTextColor(for: .needs, isDark: colorScheme == .dark)
        case .limited: return palette.failed
        }
    }

    private func budgetColor(_ state: UsageBudgetRow.State, palette: AgentFlowPalette, text: Bool) -> Color {
        switch state {
        case .ok: return text ? palette.fg3 : palette.done
        case .warning: return palette.badgeTextColor(for: .needs, isDark: colorScheme == .dark)
        case .exceeded: return palette.failed
        }
    }

    nonisolated struct LimitPresentation: Equatable, Sendable {
        let trailing: String
        let fraction: Double?
        let isNeutral: Bool
    }

    nonisolated static func limitPresentation(for window: UsageLimitWindow) -> LimitPresentation {
        guard let usedPercent = window.usedPercent else {
            return LimitPresentation(trailing: "미확인", fraction: nil, isNeutral: true)
        }
        return LimitPresentation(
            trailing: "\(usedPercent)%",
            fraction: Double(usedPercent) / 100,
            isNeutral: false
        )
    }

    private func row(
        title: String,
        trailing: String,
        trailingColor: Color,
        barColor: Color,
        fraction: Double?,
        caption: String?,
        palette: AgentFlowPalette
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            HStack {
                Text(title).font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
                Spacer(minLength: 0)
                Text(trailing).font(AgentFlowFont.monoSmall).foregroundStyle(trailingColor)
            }
            if let fraction {
                GeometryReader { proxy in
                    ZStack(alignment: .leading) {
                        Capsule()
                            .fill(palette.sunk)
                            .overlay(Capsule().strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                        Capsule()
                            .fill(barColor)
                            .frame(width: proxy.size.width * min(max(fraction, 0), 1))
                    }
                }
                .frame(height: 8)
            }
            if let caption {
                Text(caption).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
            }
        }
        .padding(AgentFlowSpace.u3)
        .agentFlowCard()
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
                    RefusalNoticeBanner(title: "장애 초안을 불러오지 못했습니다", detail: error)
                    Button {
                        store.send(.load)
                    } label: {
                        Text("다시 시도")
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                }
                if let overview = state.overview {
                    Text("공유 초안 \(overview.sharedDrafts.count) · 민감 \(overview.privateDrafts.count)")
                        .font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
                    if !overview.publishSupported {
                        InlineNotice(
                            tone: .needs,
                            icon: "lock",
                            title: "외부 전송이 꺼져 있습니다",
                            detail: "이 기기에서는 초안 확인과 저장소 지정만 할 수 있습니다. 승인과 외부 공개는 데스크톱에서 하세요."
                        )
                    } else {
                        InlineNotice(
                            tone: .needs,
                            icon: "lock",
                            title: "이 기기에서는 초안을 읽을 수만 있습니다",
                            detail: "승인과 공용 발송은 데스크톱에서만 됩니다."
                        )
                    }
                    SectionHeading(text: "공유 가능 초안")
                    if overview.sharedDrafts.isEmpty {
                        EmptyStateCard(title: "공유 가능 초안이 없습니다", detail: "접수된 장애 초안이 생기면 여기에 나옵니다.")
                    }
                    ForEach(overview.sharedDrafts) { draft in draftRow(draft, palette: palette) }
                    SectionHeading(text: "민감 · 비공개")
                    if overview.privateDrafts.isEmpty {
                        EmptyStateCard(title: "비공개 초안이 없습니다", detail: "민감 정보가 포함된 초안은 자동으로 분리됩니다.")
                    }
                    ForEach(overview.privateDrafts) { draft in draftRow(draft, palette: palette) }
                    SectionHeading(text: "미관측 / 환경 오류")
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                        HStack {
                            Text("미관측(unobserved)")
                                .font(AgentFlowFont.ui)
                                .foregroundStyle(palette.fg2)
                            Spacer(minLength: 0)
                            Text("\(overview.unobservedCount)건")
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg)
                        }
                        HStack {
                            Text("환경 오류(env_only)")
                                .font(AgentFlowFont.ui)
                                .foregroundStyle(palette.fg2)
                            Spacer(minLength: 0)
                            Text("\(overview.envOnlyCount)건")
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg)
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()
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
            HStack {
                Text(draft.ownerRepoLabel)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: 0)
                if draft.isPrivate {
                    Text("전송 차단")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.failed)
                        .padding(.horizontal, AgentFlowSpace.u2).padding(.vertical, AgentFlowLegacySpace.v3)
                        .background(Capsule(style: .continuous).fill(palette.failed.opacity(0.14)))
                        .overlay(Capsule(style: .continuous).strokeBorder(palette.failed.opacity(0.4), lineWidth: AgentFlowBorder.hairline))
                } else {
                    KindTag(draft.statusLabelKo)
                }
            }
            Text("발생 \(draft.occurrenceCount)건")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
            if let linkedIssue = draft.linkedIssue, !linkedIssue.isEmpty {
                Text(linkedIssue)
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg3)
            }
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
