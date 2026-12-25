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
        VStack(spacing: 0) {
            AgentFlowMobileHeader(
                title: "\(UserFacingCopy.needsConfirmationLabel) \(state.titleCount)",
                leading: {
                    AgentFlowCircleIconButton(systemName: "gearshape", accessibilityLabel: "설정", action: onOpenSettings)
                },
                trailing: {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        notificationsButton(palette: palette)
                        haltButton(palette: palette)
                    }
                }
            )
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    chips(state: state)

                    if let warning = state.toolApprovalsWarning {
                        RefusalNoticeBanner(title: "도구 승인 요청을 불러오지 못했습니다", detail: warning)
                    }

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

                    if !state.visibleAttention.isEmpty {
                        AgentFlowGroupedBox {
                            ForEach(Array(state.visibleAttention.enumerated()), id: \.element.id) { index, card in
                                if index > 0 {
                                    AgentFlowGroupedRowDivider()
                                }
                                cardRow(card, palette: palette)
                            }
                        }
                    }

                    if !state.visibleNotFailure.isEmpty {
                        SectionHeading(text: "실패가 아닌 것")
                        AgentFlowGroupedBox {
                            ForEach(Array(state.visibleNotFailure.enumerated()), id: \.element.id) { index, card in
                                if index > 0 {
                                    AgentFlowGroupedRowDivider()
                                }
                                cardRow(card, palette: palette)
                            }
                        }
                        Text("프로바이더 한도는 실패가 아니라 재시도 대기입니다. 빨간색 대신 재개 시각을 보여 줍니다.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                }
                .padding(.horizontal, AgentFlowLayout.screenHorizontalPadding)
                .padding(.top, AgentFlowSpace.u1)
                .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
                .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: state.filter)
            }
            .refreshable { board.send(.load) }
        }
        .screenBackground(palette)
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar)
        #endif
    }

    private func notificationsButton(palette: AgentFlowPalette) -> some View {
        AgentFlowCircleIconButton(
            systemName: "bell",
            accessibilityLabel: unreadCount > 0 ? "알림함, 안 읽음 \(unreadCount)" : "알림함",
            action: onOpenNotifications
        )
        .overlay(alignment: .topTrailing) {
            if unreadCount > 0 {
                Text(unreadCount > 99 ? "99+" : "\(unreadCount)")
                    .font(.system(size: AgentFlowLegacyTypeSize.v10, weight: .bold))
                    .monospacedDigit()
                    .foregroundStyle(Color.white)
                    .padding(.horizontal, AgentFlowSpace.u1)
                    .frame(minWidth: 18, minHeight: 18)
                    .background(Capsule(style: .continuous).fill(palette.failed))
                    .overlay(Capsule(style: .continuous).strokeBorder(palette.bg, lineWidth: AgentFlowBorder.badgeCutout))
                    .offset(x: 2, y: -2)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            }
        }
    }

    private func haltButton(palette: AgentFlowPalette) -> some View {
        Button(action: onOpenHalt) {
            HStack(spacing: AgentFlowSpace.u1) {
                Image(systemName: "stop.fill").font(.system(size: AgentFlowLegacyTypeSize.v11))
                Text(estopActive ? "전체 정지 중" : "전체 정지")
                    .font(AgentFlowFont.xxs.weight(.bold))
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
            }
            .foregroundStyle(estopActive ? Color.white : palette.stopFg)
            .padding(.horizontal, estopActive ? AgentFlowSpace.u2 : AgentFlowSpace.u3)
            .frame(minHeight: 34)
            .background(Capsule(style: .continuous).fill(estopActive ? palette.failed : palette.stopBg))
            .overlay(Capsule(style: .continuous).strokeBorder(palette.failed.opacity(0.32), lineWidth: AgentFlowBorder.hairline))
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(TactilePillButtonStyle())
        .accessibilityLabel(estopActive ? "전체 정지 중" : "전체 정지")
        .accessibilityHint("봇과 외부 채널의 정지 상태와 적용 범위를 확인합니다. 코딩 작업은 계속됩니다.")
        .accessibilityIdentifier("board-global-halt")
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
                        size: 34,
                        groundColor: palette.s1
                    )
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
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
                AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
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
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, minHeight: 68, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(TactileCardButtonStyle())
        .accessibilityElement(children: .combine)
    }
}
