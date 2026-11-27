import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct BoardView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private let board: BoardStore
    private let connection: ConnectionStore
    private let unreadCount: Int
    private let estopActive: Bool
    private let onOpenCard: (BoardCard) -> Void
    private let onOpenNotifications: () -> Void
    private let onOpenHalt: () -> Void
    private let onOpenSettings: () -> Void
    private let onPair: () -> Void

    public init(
        board: BoardStore,
        connection: ConnectionStore,
        unreadCount: Int,
        estopActive: Bool,
        onOpenCard: @escaping (BoardCard) -> Void,
        onOpenNotifications: @escaping () -> Void,
        onOpenHalt: @escaping () -> Void,
        onOpenSettings: @escaping () -> Void,
        onPair: @escaping () -> Void
    ) {
        self.board = board
        self.connection = connection
        self.unreadCount = unreadCount
        self.estopActive = estopActive
        self.onOpenCard = onOpenCard
        self.onOpenNotifications = onOpenNotifications
        self.onOpenHalt = onOpenHalt
        self.onOpenSettings = onOpenSettings
        self.onPair = onPair
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = board.state
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                header(palette: palette)
                Text("\(UserFacingCopy.needsConfirmationLabel) \(state.titleCount)")
                    .font(AgentFlowFont.display)
                    .foregroundStyle(palette.fg)
                    .accessibilityAddTraits(.isHeader)
                chips(state: state)

                if connection.state.activeProfile == nil {
                    EmptyStateCard(
                        title: "연결된 Desk가 없습니다",
                        detail: "같은 Tailnet의 Desk 데스크톱과 기기를 연결하면 확인 항목이 표시됩니다.",
                        actionTitle: "기기 연결",
                        action: onPair
                    )
                } else if let error = state.errorMessage {
                    RefusalNoticeBanner(title: "확인 목록을 불러오지 못했습니다", detail: error)
                } else if state.hasLoaded && state.cards.isEmpty {
                    EmptyStateCard(title: "처리할 항목이 없습니다", detail: "확인이 필요한 요청이나 작업이 생기면 여기에 올라옵니다.")
                }

                ForEach(state.visibleAttention) { card in
                    cardRow(card, palette: palette)
                }

                if !state.visibleNotFailure.isEmpty {
                    SectionHeading(text: "실패가 아닌 것")
                    ForEach(state.visibleNotFailure) { card in
                        cardRow(card, palette: palette)
                    }
                    Text("프로바이더 한도는 실패가 아니라 재시도 대기입니다. 빨간색 대신 재개 시각을 보여 줍니다.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
            .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: state.filter)
        }
        .refreshable { board.send(.load) }
        .screenBackground(palette)
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar)
        #endif
    }

    private func header(palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            BrandLogoView(size: 28, showTile: true)
            Spacer(minLength: 0)
            Button(action: onOpenSettings) {
                Image(systemName: "gearshape")
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(palette.fg2)
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(TactilePillButtonStyle())
            .accessibilityLabel("설정")
            Button(action: onOpenNotifications) {
                HStack(spacing: 5) {
                    Image(systemName: "bell")
                    if unreadCount > 0 {
                        Text("\(unreadCount)").font(AgentFlowFont.xxs.weight(.bold))
                    }
                }
                .foregroundStyle(palette.fg)
                .padding(.horizontal, 12)
                .frame(minHeight: 44)
                .background(Capsule(style: .continuous).fill(palette.s2))
                .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.pill, color: palette.hl))
                .overlay(Capsule(style: .continuous).strokeBorder(palette.line2, lineWidth: 1))
            }
            .buttonStyle(TactilePillButtonStyle())
            .accessibilityLabel(unreadCount > 0 ? "알림함, 안 읽음 \(unreadCount)" : "알림함")

            Button(action: onOpenHalt) {
                HStack(spacing: 5) {
                    Image(systemName: "stop.fill").font(.system(size: 11))
                    Text(estopActive ? "정지 중" : "정지").font(AgentFlowFont.xxs.weight(.bold))
                }
                .foregroundStyle(estopActive ? Color.white : palette.failed)
                .padding(.horizontal, 12)
                .frame(minHeight: 44)
                .background(Capsule(style: .continuous).fill(estopActive ? palette.failed : palette.failed.opacity(0.14)))
                .overlay(Capsule(style: .continuous).strokeBorder(palette.failed.opacity(0.38), lineWidth: 1))
            }
            .buttonStyle(TactilePillButtonStyle())
            .accessibilityLabel(estopActive ? "전체 봇 멈춤 중" : "전체 봇 멈춤")
        }
        .padding(.top, AgentFlowSpace.u2)
    }

    private func chips(state: BoardState) -> some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: AgentFlowSpace.u2) {
                ForEach(state.visibleFilters, id: \.self) { filter in
                    switch filter {
                    case .all:
                        FilterChip(title: "전체", count: state.count(for: .all), isSelected: state.filter == .all) {
                            board.send(.select(.all))
                        }
                    case .kind(let kind):
                        FilterChip(
                            title: kind.filterLabelKo,
                            count: state.count(for: filter),
                            glyph: kind.glyph,
                            isSelected: state.filter == filter
                        ) {
                            board.send(.select(filter))
                        }
                    }
                }
            }
        }
    }

    private func cardRow(_ card: BoardCard, palette: AgentFlowPalette) -> some View {
        Button {
            onOpenCard(card)
        } label: {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                HStack(alignment: .top, spacing: AgentFlowSpace.u3) {
                    BotCharacterView(
                        seed: card.characterSeed,
                        state: estopActive ? .estopped : card.botCharacterState,
                        size: 32,
                        groundColor: palette.s1
                    )
                    VStack(alignment: .leading, spacing: 3) {
                        Text(card.title)
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                            .multilineTextAlignment(.leading)
                        if let amount = card.summary?.amount {
                            Text(amount.display)
                                .font(AgentFlowFont.mono.weight(.semibold))
                                .foregroundStyle(palette.fg)
                        }
                        let meta = card.metaLine(now: Date())
                        if !meta.isEmpty {
                            Text(meta)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                                .multilineTextAlignment(.leading)
                        }
                    }
                    Spacer(minLength: 0)
                    KindTag(card.primaryCategoryLabelKo)
                }
                AgentFlowWrapLayout(spacing: 7) {
                    CardStateBadge(state: card.cardState, rawLabel: card.rawState)
                    if card.waitingKind != .none {
                        WaitingKindChip(
                            kind: card.waitingKind,
                            resumeAt: card.waitingKind == .providerBackoff ? card.retryAt.map { BoardCard.clock($0) } : nil
                        )
                    }
                    if let label = card.localizedKindLabelKo, label != card.primaryCategoryLabelKo {
                        KindTag(label)
                    }
                }
            }
            .padding(13)
            .frame(maxWidth: .infinity, alignment: .leading)
            .agentFlowCard()
        }
        .buttonStyle(TactileCardButtonStyle())
        .accessibilityElement(children: .combine)
    }
}
