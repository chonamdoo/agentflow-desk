import AgentFlowAGUI
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct BotsListView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let store: MviStore<BotsState, BotsIntent, BotsEffect>
    private let onSelectBot: (BotSummary) -> Void

    public init(
        store: MviStore<BotsState, BotsIntent, BotsEffect>,
        onSelectBot: @escaping (BotSummary) -> Void
    ) {
        self.store = store
        self.onSelectBot = onSelectBot
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if let error = store.state.errorMessage {
                    RefusalNoticeBanner(title: "Bot List Unavailable", detail: error)
                }

                if store.state.bots.isEmpty && !store.state.isLoading {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text("No Bots Loaded")
                            .font(AgentFlowFont.h2)
                            .foregroundStyle(palette.fg)
                        Text("Connect to your AgentFlow Desk server over Tailscale VPN or LAN to inspect active bots and live AG-UI streams.")
                            .font(AgentFlowFont.body)
                            .foregroundStyle(palette.fg2)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(AgentFlowSpace.u4)
                    .agentFlowCard()
                } else {
                    ForEach(store.state.bots) { bot in
                        Button {
                            store.send(.selectBot(bot.id))
                            onSelectBot(bot)
                        } label: {
                            botRow(bot, palette: palette)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
            .padding(AgentFlowSpace.u4)
        }
        .background(palette.bg.ignoresSafeArea())
        .navigationTitle("Bots")
        .refreshable {
            store.send(.load)
        }
    }

    private func botRow(_ bot: BotSummary, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u3) {
            RemoteAvatarView(url: bot.avatarURL, seed: bot.slug, state: bot.state, size: 38)
            VStack(alignment: .leading, spacing: 3) {
                Text(bot.displayName)
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                Text("\(bot.slug) · epoch \(bot.policyEpoch)")
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg3)
            }
            Spacer(minLength: 0)
            VStack(alignment: .trailing, spacing: 4) {
                CardStateBadge(state: bot.cardState)
                if bot.pendingApprovals > 0 {
                    Text("\(bot.pendingApprovals) waiting")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.needs)
                }
            }
        }
        .padding(AgentFlowSpace.u3)
        .agentFlowCard()
    }
}

public struct BotLiveRunView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let botId: String
    private let botName: String
    private let runId: String?
    @State private var viewModel: BotLiveStreamViewModel
    private let onOpenDiff: (String) -> Void

    public init(
        botId: String,
        botName: String,
        runId: String?,
        viewModel: BotLiveStreamViewModel = BotLiveStreamViewModel(),
        onOpenDiff: @escaping (String) -> Void
    ) {
        self.botId = botId
        self.botName = botName
        self.runId = runId
        self._viewModel = State(initialValue: viewModel)
        self.onOpenDiff = onOpenDiff
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = viewModel.sessionState
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                streamHeader(state: state, palette: palette)

                if let interrupt = state.activeInterrupt {
                    RefusalNoticeBanner(
                        title: "Run Interrupted · NEEDS_YOU",
                        detail: "\(interrupt.reason) (id: \(interrupt.id))"
                    )
                }

                if let runError = state.lastRunError {
                    RefusalNoticeBanner(title: "Run Error", detail: runError)
                }

                if !state.activeSteps.isEmpty {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text("Active Steps")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg2)
                        ForEach(state.activeSteps, id: \.self) { step in
                            HStack(spacing: 8) {
                                ProgressView()
                                    .controlSize(.small)
                                Text(step)
                                    .font(AgentFlowFont.monoSmall)
                                    .foregroundStyle(palette.fg)
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()
                }

                ForEach(state.messages) { message in
                    BotProseCard(agentName: botName, text: message.text)
                }

                ForEach(state.toolCalls) { tool in
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Image(systemName: "wrench.and.screwdriver")
                                .foregroundStyle(palette.running)
                            Text(tool.name)
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg)
                            Spacer(minLength: 0)
                            Text(tool.isFinished ? "done" : "running")
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(tool.isFinished ? palette.done : palette.running)
                        }
                        if !tool.argumentsBuffer.isEmpty {
                            Text(tool.argumentsBuffer)
                                .font(AgentFlowFont.mono)
                                .foregroundStyle(palette.fg3)
                        }
                        if let result = tool.resultContent {
                            Text(result)
                                .font(AgentFlowFont.mono)
                                .foregroundStyle(palette.fg2)
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()
                }

                if let activeRun = state.activeRunId ?? runId {
                    Button("Inspect Run Diff & Evidence") {
                        onOpenDiff(activeRun)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                }
            }
            .padding(AgentFlowSpace.u4)
        }
        .background(palette.bg.ignoresSafeArea())
        .navigationTitle(botName)
        .onAppear {
            viewModel.connect(botId: botId, runId: runId)
        }
        .onDisappear {
            viewModel.disconnect()
        }
    }

    private func streamHeader(state: AgUiSessionState, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u3) {
            BotCharacterView(
                seed: botId,
                state: state.estopActive ? .estopped : (state.isRunning ? .working : .idle),
                size: 38
            )
            VStack(alignment: .leading, spacing: 3) {
                Text(botName)
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                Text(connectionLabel(state.connectionStatus))
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg3)
            }
            Spacer(minLength: 0)
            CardStateBadge(state: state.activeInterrupt != nil ? .needsYou : (state.isRunning ? .working : .idle))
        }
        .padding(AgentFlowSpace.u3)
        .agentFlowCard()
    }

    private func connectionLabel(_ status: AgUiStreamConnectionStatus) -> String {
        switch status {
        case .disconnected: return "AG-UI disconnected"
        case .connecting: return "AG-UI connecting..."
        case .connected: return "AG-UI live SSE"
        case .reconnecting(let attempt): return "AG-UI reconnecting (#\(attempt))..."
        case .failed(let message): return "AG-UI failed: \(message)"
        }
    }
}
