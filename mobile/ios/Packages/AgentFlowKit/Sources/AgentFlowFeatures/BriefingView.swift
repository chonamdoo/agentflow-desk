import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

/// 브리핑: facts counted from the board, plus a quick instruction to the orchestrator.
/// Approvals are never voice-driven.
public struct BriefingView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let board: BoardStore
    private let orchestrator: OrchestratorStore
    private let connection: ConnectionStore
    @FocusState private var focused: Bool

    public init(board: BoardStore, orchestrator: OrchestratorStore, connection: ConnectionStore) {
        self.board = board
        self.orchestrator = orchestrator
        self.connection = connection
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let boardState = board.state
        let state = orchestrator.state
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if connection.state.activeProfile == nil {
                    EmptyStateCard(title: "연결된 Desk가 없습니다", detail: "기기를 연결하면 오늘의 요약이 여기에 나옵니다.")
                } else {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                        Text("오늘")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg4)
                        Text(summary(boardState))
                            .font(AgentFlowFont.body)
                            .foregroundStyle(palette.fg)
                        Text("에이전트 보고(미검증) — 상태가 아니라 요약입니다.")
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(palette.fg4)
                    }
                    .padding(AgentFlowSpace.u4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                }

                ForEach(state.messages) { message in
                    if message.role == .orchestrator {
                        BotProseCard(agentName: "오케스트레이터", text: message.text)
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
                    .buttonStyle(.plain)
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
            .padding(AgentFlowSpace.u4)
        }
        .screenBackground(palette)
        .navigationTitle("브리핑")
    }

    private func summary(_ state: BoardState) -> String {
        guard state.hasLoaded else { return "보드를 불러오는 중입니다." }
        var parts = ["사람 승인 \(state.titleCount)건이 대기 중입니다."]
        if let oldest = state.attentionCards.compactMap({ $0.waitingSince }).min() {
            parts.append("가장 오래 기다린 것은 \(RelativeAge.label(from: oldest, now: Date()))입니다.")
        }
        let blocked = state.cards.filter { $0.cardState == .blocked }.count
        if blocked > 0 { parts.append("막힌 run이 \(blocked)건 있습니다.") }
        return parts.joined(separator: " ")
    }
}
