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
            HStack(spacing: AgentFlowSpace.u1_5) {
                NaraHead(
                    title: "\(UserFacingCopy.needsConfirmationLabel) \(state.titleCount)",
                    leading: NaraHeadAction(
                        id: "board-open-settings",
                        systemImage: "gearshape",
                        label: "설정",
                        action: onOpenSettings
                    ),
                    actions: [
                        NaraHeadAction(
                            id: "board-open-notifications",
                            systemImage: unreadCount > 0 ? "bell.badge" : "bell",
                            label: unreadCount > 0 ? "알림함, 안 읽음 \(unreadCount)" : "알림함",
                            action: onOpenNotifications
                        )
                    ]
                )
                if estopActive {
                    haltButton(palette: palette)
                        .padding(.trailing, AgentFlowSpace.u3)
                }
            }
            .padding(.vertical, AgentFlowSpace.u0_5)
            .background(palette.bg)
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    chips(state: state)

                    if let warning = state.toolApprovalsWarning {
                        RefusalNoticeBanner(title: "도구 승인 요청을 불러오지 못했습니다", detail: warning)
                    }

                    if connection.state.activeProfile == nil {
                        NaraNote(
                            message: "연결된 Nara가 없습니다",
                            reason: "같은 Tailnet의 Nara 데스크톱과 기기를 연결하면 확인 항목이 표시됩니다.",
                            tone: .neutral,
                            actionTitle: "기기 연결",
                            actionIdentifier: "board-pair-button",
                            onAction: onPair
                        )
                    } else if let error = state.errorMessage {
                        NaraNote(
                            message: "확인 목록을 불러오지 못했습니다",
                            reason: error,
                            tone: .failed,
                            actionTitle: NaraCopy.retryAction,
                            actionIdentifier: "board-retry-button",
                            onAction: { board.send(.load) }
                        )
                    } else if state.hasLoaded && state.cards.isEmpty {
                        NaraNote(
                            message: "처리할 항목이 없습니다",
                            reason: "확인이 필요한 요청이나 작업이 생기면 여기에 올라옵니다.",
                            tone: .neutral
                        )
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

    private func haltButton(palette: AgentFlowPalette) -> some View {
        Button(action: onOpenHalt) {
            HStack(spacing: AgentFlowSpace.u1) {
                Image(systemName: "stop.fill")
                    .font(.system(size: AgentFlowTypeSize.xxxs))
                    .foregroundStyle(estopActive ? palette.failed : palette.fg)
                Text(estopActive ? "전체 정지 중" : "전체 정지")
                    .font(AgentFlowFont.xxs.weight(.bold))
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
            }
            .foregroundStyle(palette.fg)
            .padding(.horizontal, estopActive ? AgentFlowSpace.u2 : AgentFlowSpace.u3)
            .frame(minHeight: AgentFlowComponentSize.controlMd)
            .background(Capsule(style: .continuous).fill(palette.stopBg))
            .overlay(Capsule(style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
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
