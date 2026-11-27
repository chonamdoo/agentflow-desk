import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct BriefingView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let board: BoardStore
    private let orchestrator: OrchestratorStore
    private let connection: ConnectionStore
    private let unreadCount: Int
    private let estopActive: Bool
    private let onOpenCard: (BoardCard) -> Void
    private let onOpenConfirmations: () -> Void
    private let onOpenNotifications: () -> Void
    private let onOpenHalt: () -> Void
    private let onOpenSettings: () -> Void
    private let onPair: () -> Void
    @FocusState private var focused: Bool

    public init(
        board: BoardStore,
        orchestrator: OrchestratorStore,
        connection: ConnectionStore,
        unreadCount: Int = 0,
        estopActive: Bool = false,
        onOpenCard: @escaping (BoardCard) -> Void = { _ in },
        onOpenConfirmations: @escaping () -> Void = {},
        onOpenNotifications: @escaping () -> Void = {},
        onOpenHalt: @escaping () -> Void = {},
        onOpenSettings: @escaping () -> Void = {},
        onPair: @escaping () -> Void = {}
    ) {
        self.board = board
        self.orchestrator = orchestrator
        self.connection = connection
        self.unreadCount = unreadCount
        self.estopActive = estopActive
        self.onOpenCard = onOpenCard
        self.onOpenConfirmations = onOpenConfirmations
        self.onOpenNotifications = onOpenNotifications
        self.onOpenHalt = onOpenHalt
        self.onOpenSettings = onOpenSettings
        self.onPair = onPair
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let boardState = board.state
        let state = orchestrator.state
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                header(palette: palette)
                Text(UserFacingCopy.homeTitle)
                    .font(AgentFlowFont.display)
                    .foregroundStyle(palette.fg)
                    .accessibilityAddTraits(.isHeader)

                if connection.state.activeProfile == nil {
                    EmptyStateCard(
                        title: "연결된 Desk가 없습니다",
                        detail: "기기를 연결하면 오늘의 요약과 최근 작업이 여기에 표시됩니다.",
                        actionTitle: "기기 연결",
                        action: onPair
                    )
                } else {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                        HStack {
                            Text("오늘 요약")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg4)
                            Spacer(minLength: 0)
                            if boardState.titleCount > 0 {
                                Button(action: onOpenConfirmations) {
                                    Text("확인 \(boardState.titleCount)건 보기")
                                        .font(AgentFlowFont.xxs.weight(.semibold))
                                        .foregroundStyle(palette.badgeTextColor(for: .needs, isDark: colorScheme == .dark))
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        Text(summary(boardState))
                            .font(AgentFlowFont.body)
                            .foregroundStyle(palette.fg)
                        Text("참고 요약 — 실제 상태는 각 작업 카드에서 확인하세요.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg4)
                    }
                    .padding(AgentFlowSpace.u4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()

                    let recentCards = Array(boardState.attentionCards.prefix(3))
                    if !recentCards.isEmpty {
                        SectionHeading(text: "진행 · 확인 카드")
                        ForEach(recentCards) { card in
                            Button {
                                onOpenCard(card)
                            } label: {
                                HStack(spacing: AgentFlowSpace.u3) {
                                    BotCharacterView(
                                        seed: card.characterSeed,
                                        state: estopActive ? .estopped : card.botCharacterState,
                                        size: 30,
                                        groundColor: palette.s1
                                    )
                                    VStack(alignment: .leading, spacing: 3) {
                                        Text(card.title)
                                            .font(AgentFlowFont.ui.weight(.semibold))
                                            .foregroundStyle(palette.fg)
                                            .lineLimit(1)
                                        let meta = card.metaLine(now: Date())
                                        if !meta.isEmpty {
                                            Text(meta)
                                                .font(AgentFlowFont.xxs)
                                                .foregroundStyle(palette.fg3)
                                                .lineLimit(1)
                                        }
                                    }
                                    Spacer(minLength: 0)
                                    CardStateBadge(state: card.cardState, rawLabel: card.rawState)
                                }
                                .padding(AgentFlowSpace.u3)
                                .frame(maxWidth: .infinity, minHeight: 54, alignment: .leading)
                                .agentFlowCard()
                            }
                            .buttonStyle(TactileCardButtonStyle())
                        }
                    }
                }

                ForEach(state.messages) { message in
                    if message.role == .orchestrator {
                        BotProseCard(agentName: UserFacingCopy.homeAssistantName, text: message.text)
                    } else {
                        Text(message.text)
                            .font(AgentFlowFont.body)
                            .foregroundStyle(palette.fg2)
                            .frame(maxWidth: .infinity, alignment: .trailing)
                    }
                }
                if let error = state.errorMessage {
                    RefusalNoticeBanner(title: "지시를 보내지 못했습니다", detail: error)
                }

                SectionHeading(text: "빠른 지시")
                HStack(spacing: AgentFlowSpace.u2) {
                    TextField("지시를 말하거나 입력하세요", text: Binding(
                        get: { state.composerText },
                        set: { orchestrator.send(.updateComposer($0)) }
                    ))
                    .focused($focused)
                    .submitLabel(.send)
                    .onSubmit { orchestrator.send(.submitPrompt) }
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg)
                    .padding(.horizontal, 12)
                    .frame(minHeight: 44)
                    .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.sunk))
                    .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line2, lineWidth: 1))
                    Button {
                        focused = false
                        orchestrator.send(.submitPrompt)
                    } label: {
                        Image(systemName: state.isSending ? "hourglass" : "arrow.up")
                            .font(.system(size: 16, weight: .semibold))
                            .foregroundStyle(palette.actionInk)
                            .frame(width: 44, height: 44)
                            .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.action))
                    }
                    .buttonStyle(TactilePillButtonStyle())
                    .opacity(state.isSending || state.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? 0.36 : 1.0)
                    .disabled(state.isSending || state.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    .accessibilityLabel("보내기")
                }
                InlineNotice(
                    tone: .needs,
                    icon: "mic.slash",
                    title: "음성으로는 승인할 수 없습니다",
                    detail: "음성 입력은 지시만 받습니다. 승인·거절·정지 해제는 화면에서 직접 눌러야 합니다."
                )
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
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
                    Text(estopActive ? "멈춤 중" : "전체 멈춤").font(AgentFlowFont.xxs.weight(.bold))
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

    private func summary(_ state: BoardState) -> String {
        guard state.hasLoaded else { return "현재 상태를 불러오는 중입니다." }
        var parts = ["확인 필요 항목 \(state.titleCount)건이 대기 중입니다."]
        if let oldest = state.attentionCards.compactMap({ $0.waitingSince }).min() {
            parts.append("가장 오래 기다린 항목은 \(RelativeAge.label(from: oldest, now: Date()))입니다.")
        }
        let blocked = state.cards.filter { $0.cardState == .blocked }.count
        if blocked > 0 { parts.append("막힌 작업이 \(blocked)건 있습니다.") }
        return parts.joined(separator: " ")
    }
}
