import AgentFlowAGUI
import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

/// 스레드: bot conversations and rooms from the bot ledger.
public struct ThreadsView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let bots: BotsStore
    private let connection: ConnectionStore
    private let onOpenBot: (BotSummary) -> Void
    private let onPair: () -> Void

    public init(bots: BotsStore, connection: ConnectionStore, onOpenBot: @escaping (BotSummary) -> Void, onPair: @escaping () -> Void) {
        self.bots = bots
        self.connection = connection
        self.onOpenBot = onOpenBot
        self.onPair = onPair
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = bots.state
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if connection.state.activeProfile == nil {
                    EmptyStateCard(
                        title: "연결된 Desk가 없습니다",
                        detail: "기기를 연결하면 봇 스레드와 룸이 여기에 나옵니다.",
                        actionTitle: "기기 연결",
                        action: onPair
                    )
                } else if let error = state.errorMessage {
                    RefusalNoticeBanner(title: "스레드를 불러오지 못했습니다", detail: error)
                }
                if let detail = state.detailError {
                    RefusalNoticeBanner(title: "일부를 불러오지 못했습니다", detail: detail)
                }
                if connection.state.activeProfile != nil, state.errorMessage == nil, state.bots.isEmpty && !state.isLoading {
                    EmptyStateCard(title: "봇이 없습니다", detail: "Desk에 등록된 봇이 생기면 여기에 나옵니다.")
                }

                ForEach(state.bots) { bot in
                    Button {
                        onOpenBot(bot)
                    } label: {
                        HStack(spacing: AgentFlowSpace.u3) {
                            RemoteAvatarView(url: bot.avatarURL, seed: bot.slug, state: bot.state, size: 36, groundColor: palette.s1)
                            VStack(alignment: .leading, spacing: 3) {
                                Text(bot.displayName)
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                Text("\(bot.role) · epoch \(bot.policyEpoch)")
                                    .font(AgentFlowFont.monoSmall)
                                    .foregroundStyle(palette.fg3)
                            }
                            Spacer(minLength: 0)
                            VStack(alignment: .trailing, spacing: 4) {
                                CardStateBadge(state: bot.cardState)
                                if bot.pendingApprovals > 0 {
                                    Text("승인 \(bot.pendingApprovals)")
                                        .font(AgentFlowFont.xxxs)
                                        .foregroundStyle(palette.needs)
                                }
                            }
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(minHeight: 56)
                        .agentFlowCard()
                    }
                    .buttonStyle(.plain)
                }

                if !state.rooms.isEmpty {
                    SectionHeading(text: "룸")
                    ForEach(state.rooms) { room in
                        VStack(alignment: .leading, spacing: 4) {
                            Text(room.name)
                                .font(AgentFlowFont.ui.weight(.semibold))
                                .foregroundStyle(palette.fg)
                            Text("\(room.mode) · 멤버 \(room.memberCount) · 최대 hop \(room.maxHops) · \(room.state)")
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg3)
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
                        .agentFlowCard()
                    }
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
        }
        .refreshable { bots.send(.load) }
        .screenBackground(palette)
        .navigationTitle("스레드")
    }
}

/// One bot's live AG-UI run plus a prompt composer. Prompts go to the existing bot run verb.
public struct BotLiveRunView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let botId: String
    private let botName: String
    private let runId: String?
    private let hasPendingApproval: Bool
    private let promptError: String?
    private let acceptedSubmissions: [String: String]
    private let failedSubmissions: [String: String]
    private let pendingSubmissions: Set<String>
    private let onSendPrompt: (String) -> Void
    private let onSubmitForm: (String, [String: String]) -> Void
    private let onOpenApproval: (String) -> Void
    private let onOpenApprovals: () -> Void
    @State private var viewModel = BotLiveStreamViewModel()
    @State private var draft = ""
    @FocusState private var composerFocused: Bool

    public init(
        botId: String,
        botName: String,
        runId: String?,
        hasPendingApproval: Bool,
        promptError: String? = nil,
        acceptedSubmissions: [String: String] = [:],
        failedSubmissions: [String: String] = [:],
        pendingSubmissions: Set<String> = [],
        onSendPrompt: @escaping (String) -> Void,
        onSubmitForm: @escaping (String, [String: String]) -> Void,
        onOpenApproval: @escaping (String) -> Void,
        onOpenApprovals: @escaping () -> Void
    ) {
        self.botId = botId
        self.botName = botName
        self.runId = runId
        self.hasPendingApproval = hasPendingApproval
        self.promptError = promptError
        self.acceptedSubmissions = acceptedSubmissions
        self.failedSubmissions = failedSubmissions
        self.pendingSubmissions = pendingSubmissions
        self.onSendPrompt = onSendPrompt
        self.onSubmitForm = onSubmitForm
        self.onOpenApproval = onOpenApproval
        self.onOpenApprovals = onOpenApprovals
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = viewModel.sessionState
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                HStack(spacing: AgentFlowSpace.u3) {
                    BotCharacterView(
                        seed: botId,
                        state: state.activeInterrupt != nil ? .needsYou : (state.isRunning ? .working : .idle),
                        size: 38,
                        groundColor: palette.bg
                    )
                    VStack(alignment: .leading, spacing: 3) {
                        Text(botName).font(AgentFlowFont.title).foregroundStyle(palette.fg)
                        Text(connectionLabel(state.connectionStatus))
                            .font(AgentFlowFont.monoSmall)
                            .foregroundStyle(palette.fg3)
                    }
                    Spacer(minLength: 0)
                    CardStateBadge(state: state.activeInterrupt != nil ? .needsYou : (state.isRunning ? .working : .idle))
                }

                if let interrupt = state.activeInterrupt {
                    RefusalNoticeBanner(title: "사람 승인 대기", detail: "\(interrupt.reason) (id: \(interrupt.id))")
                }
                if let promptError {
                    RefusalNoticeBanner(title: "지시를 보내지 못했습니다", detail: promptError)
                }
                if let runError = state.lastRunError {
                    RefusalNoticeBanner(title: "run 오류", detail: runError)
                }

                ForEach(state.activeSteps, id: \.self) { step in
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text(step).font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg)
                    }
                }

                ForEach(state.messages) { message in
                    BotProseCard(agentName: botName, text: message.text)
                }

                ForEach(state.activities) { activity in
                    if let block = GenUiActivityMapper.block(from: activity, agentName: botName) {
                        // 접수 only once the server returned the approval it created for this block.
                        let approvalId = acceptedSubmissions[block.id]
                        GenUiFrameView(
                            block: block,
                            isSubmitted: approvalId != nil || block.isSubmitted,
                            isSending: pendingSubmissions.contains(block.id)
                        ) { values in
                            onSubmitForm(block.id, values)
                        }
                        if pendingSubmissions.contains(block.id) {
                            InlineNotice(tone: .needs, icon: "hourglass", title: "보내는 중", detail: "호스트의 답을 기다립니다.")
                        } else if let approvalId {
                            InlineNotice(tone: .done, icon: "checkmark", title: "승인 카드가 만들어졌습니다", detail: "승인 \(approvalId) · 사람이 결정하기 전에는 아무것도 실행되지 않습니다.")
                            Button("승인 보기") { onOpenApproval(approvalId) }
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                                .accessibilityIdentifier("genui-open-approval")
                        } else if block.isSubmitted {
                            InlineNotice(tone: .done, icon: "checkmark", title: "이미 보냈습니다", detail: "이 화면은 한 번만 보낼 수 있습니다.")
                        } else if let failure = failedSubmissions[block.id] {
                            RefusalNoticeBanner(title: "보내지 못했습니다", detail: failure)
                        }
                    }
                }

                ForEach(state.toolCalls) { tool in
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Image(systemName: "wrench.and.screwdriver").foregroundStyle(palette.running)
                            Text(tool.name).font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg)
                            Spacer(minLength: 0)
                            Text(tool.isFinished ? "완료" : "실행 중")
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(tool.isFinished ? palette.done : palette.running)
                        }
                        if let result = tool.resultContent {
                            Text(result).font(AgentFlowFont.mono).foregroundStyle(palette.fg2)
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()
                }

                if hasPendingApproval {
                    Button("대기 중인 승인 보기", action: onOpenApprovals)
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                }
            }
            .padding(AgentFlowSpace.u4)
        }
        .scrollDismissesKeyboard(.immediately)
        .screenBackground(palette)
        .navigationTitle(botName)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .safeAreaInset(edge: .bottom) {
            HStack(spacing: AgentFlowSpace.u2) {
                TextField("\(botName)에게 지시", text: $draft)
                    .focused($composerFocused)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg)
                    .padding(.horizontal, 12)
                    .frame(minHeight: 44)
                    .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.sunk))
                    .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line2, lineWidth: 1))
                Button {
                    let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
                    guard !text.isEmpty else { return }
                    onSendPrompt(text)
                    draft = ""
                    composerFocused = false
                } label: {
                    Image(systemName: "arrow.up")
                        .font(.system(size: 16, weight: .semibold))
                        .foregroundStyle(palette.actionInk)
                        .frame(width: 44, height: 44)
                        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.action))
                }
                .buttonStyle(.plain)
                .opacity(draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? 0.36 : 1.0)
                .disabled(draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityLabel("보내기")
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, AgentFlowSpace.u2)
            .background(palette.s2)
            .overlay(alignment: .top) {
                Rectangle().fill(palette.line2).frame(height: 0.5)
            }
        }
        .onChange(of: state.isRunning) { wasRunning, isRunning in
            // 읽어 주기: the turn just ended, so read the bot's last message once.
            guard wasRunning, !isRunning, DevicePreferences.readAloud(),
                  let last = viewModel.sessionState.messages.last?.text else { return }
            SpeechReader.shared.speak(last)
        }
        .onAppear { viewModel.connect(botId: botId, runId: runId) }
        .onDisappear {
            viewModel.disconnect()
            SpeechReader.shared.stop()
        }
    }

    private func connectionLabel(_ status: AgUiStreamConnectionStatus) -> String {
        switch status {
        case .disconnected: return "AG-UI 연결 끊김"
        case .connecting: return "AG-UI 연결 중"
        case .connected: return "AG-UI 실시간"
        case .reconnecting(let attempt): return "AG-UI 재연결 중 (#\(attempt))"
        case .failed(let message): return "AG-UI 실패 · \(message)"
        }
    }
}
