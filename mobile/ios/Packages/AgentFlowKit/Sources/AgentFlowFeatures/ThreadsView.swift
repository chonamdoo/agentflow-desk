import AgentFlowAGUI
import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct ThreadsView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let bots: BotsStore
    private let connection: ConnectionStore
    private let onOpenBot: (BotSummary) -> Void
    private let onOpenCatalog: (() -> Void)?
    private let onPair: () -> Void

    public init(
        bots: BotsStore,
        connection: ConnectionStore,
        onOpenBot: @escaping (BotSummary) -> Void,
        onOpenCatalog: (() -> Void)? = nil,
        onPair: @escaping () -> Void
    ) {
        self.bots = bots
        self.connection = connection
        self.onOpenBot = onOpenBot
        self.onOpenCatalog = onOpenCatalog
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
                        detail: "기기를 연결하면 봇 대화와 그룹 대화가 여기에 표시됩니다.",
                        actionTitle: "기기 연결",
                        action: onPair
                    )
                } else {
                    if let onOpenCatalog {
                        Button(action: onOpenCatalog) {
                            NavRowLabel(
                                title: UserFacingCopy.botCatalogTitle,
                                subtitle: "템플릿 구성을 읽기 전용으로 둘러보기"
                            )
                            .agentFlowCard()
                        }
                        .buttonStyle(TactileCardButtonStyle())
                        .accessibilityIdentifier("bots-open-catalog")
                    }
                    if let error = state.errorMessage {
                        RefusalNoticeBanner(title: "봇 목록을 불러오지 못했습니다", detail: error)
                    }
                }
                if let detail = state.detailError {
                    RefusalNoticeBanner(title: "일부를 불러오지 못했습니다", detail: detail)
                }
                if connection.state.activeProfile != nil, state.errorMessage == nil, state.bots.isEmpty && !state.isLoading {
                    EmptyStateCard(title: "봇이 없습니다", detail: "Desk에 등록된 봇이 생기면 여기에 표시됩니다.")
                }

                if connection.state.activeProfile != nil, (!state.bots.isEmpty || !state.rooms.isEmpty) {
                    HStack {
                        KindTag("봇 \(state.bots.count) · 그룹 \(state.rooms.count)")
                        Spacer(minLength: 0)
                    }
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
                                Text("\(UserFacingCopy.botRoleLabelKo(bot.role)) · \(bot.approvalMode.labelKo)")
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg3)
                            }
                            Spacer(minLength: 0)
                            VStack(alignment: .trailing, spacing: 4) {
                                CardStateBadge(state: bot.cardState)
                                if bot.pendingApprovals > 0 {
                                    Text("확인 \(bot.pendingApprovals)")
                                        .font(AgentFlowFont.xxxs)
                                        .foregroundStyle(palette.badgeTextColor(for: .needs, isDark: colorScheme == .dark))
                                }
                            }
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(minHeight: 56)
                        .agentFlowCard()
                    }
                    .buttonStyle(TactileCardButtonStyle())
                }

                if !state.rooms.isEmpty {
                    SectionHeading(text: "그룹 대화")
                    ForEach(state.rooms) { room in
                        HStack(spacing: AgentFlowSpace.u3) {
                            VStack(alignment: .leading, spacing: 4) {
                                Text(room.name)
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                Text(room.metaLine)
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg3)
                            }
                            Spacer(minLength: 0)
                            Image(systemName: "chevron.right")
                                .font(.system(size: 12, weight: .semibold))
                                .foregroundStyle(palette.fg4)
                        }
                        .padding(13)
                        .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
                        .agentFlowCard()
                    }
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u2)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .refreshable { bots.send(.load) }
        .screenBackground(palette)
        .navigationTitle(UserFacingCopy.botsTitle)
    }
}

public struct BotLiveRunView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    private let botId: String
    private let botName: String
    private let runId: String?
    private let botSummary: BotSummary?
    private let deliverables: [DeliverableReceipt]
    private let hasPendingApproval: Bool
    private let promptError: String?
    private let acceptedSubmissions: [String: String]
    private let failedSubmissions: [String: String]
    private let pendingSubmissions: Set<String>
    private let mcpInstalls: [McpInstallSummary]
    private let canToggleMcp: Bool
    private let mcpBusyInstallIds: Set<String>
    private let mcpError: String?
    private let sessionScope: MobileScope?
    private let estopActive: Bool
    private let hostMode: HostMode?
    private let browserCapabilities: BotBrowserCapabilities
    private let routines: [BotRoutineSummary]
    private let routineBusyIds: Set<String>
    private let routineError: String?
    private let botToggleBusy: Bool
    private let botToggleError: String?
    private let workflowRuns: [WorkflowRunSummary]
    private let handoffsByRunId: [String: [WorkflowHandoffSummary]]
    private let workflowBusyRunIds: Set<String>
    private let workflowError: String?
    private let onToggleMcp: ((String, Bool) -> Void)?
    private let onToggleBotState: ((Bool) -> Void)?
    private let onToggleRoutine: ((String, Bool) -> Void)?
    private let onCompleteHandoff: ((String, String, ApprovalResolution, String?) -> Void)?
    private let onLoadScreenshot: ((String) async throws -> Data)?
    private let onResolveBrowserWall: ((String, String?) -> Void)?
    private let onSendPrompt: (String) -> Void
    private let onSubmitForm: (String, [String: String]) -> Void
    private let onOpenApproval: (String) -> Void
    private let onOpenApprovals: () -> Void
    @State private var viewModel = BotLiveStreamViewModel()
    @State private var draft = ""
    @State private var diagnosticsExpanded = false
    @FocusState private var composerFocused: Bool

    public init(
        botId: String,
        botName: String,
        runId: String?,
        botSummary: BotSummary? = nil,
        deliverables: [DeliverableReceipt] = [],
        hasPendingApproval: Bool,
        promptError: String? = nil,
        acceptedSubmissions: [String: String] = [:],
        failedSubmissions: [String: String] = [:],
        pendingSubmissions: Set<String> = [],
        mcpInstalls: [McpInstallSummary] = [],
        canToggleMcp: Bool = false,
        mcpBusyInstallIds: Set<String> = [],
        mcpError: String? = nil,
        sessionScope: MobileScope? = .standard,
        estopActive: Bool = false,
        hostMode: HostMode? = nil,
        browserCapabilities: BotBrowserCapabilities = BotBrowserCapabilities(),
        routines: [BotRoutineSummary] = [],
        routineBusyIds: Set<String> = [],
        routineError: String? = nil,
        botToggleBusy: Bool = false,
        botToggleError: String? = nil,
        workflowRuns: [WorkflowRunSummary] = [],
        handoffsByRunId: [String: [WorkflowHandoffSummary]] = [:],
        workflowBusyRunIds: Set<String> = [],
        workflowError: String? = nil,
        onToggleMcp: ((String, Bool) -> Void)? = nil,
        onToggleBotState: ((Bool) -> Void)? = nil,
        onToggleRoutine: ((String, Bool) -> Void)? = nil,
        onCompleteHandoff: ((String, String, ApprovalResolution, String?) -> Void)? = nil,
        onLoadScreenshot: ((String) async throws -> Data)? = nil,
        onResolveBrowserWall: ((String, String?) -> Void)? = nil,
        onSendPrompt: @escaping (String) -> Void,
        onSubmitForm: @escaping (String, [String: String]) -> Void,
        onOpenApproval: @escaping (String) -> Void,
        onOpenApprovals: @escaping () -> Void
    ) {
        self.botId = botId
        self.botName = botName
        self.runId = runId
        self.botSummary = botSummary
        self.deliverables = deliverables
        self.hasPendingApproval = hasPendingApproval
        self.promptError = promptError
        self.acceptedSubmissions = acceptedSubmissions
        self.failedSubmissions = failedSubmissions
        self.pendingSubmissions = pendingSubmissions
        self.mcpInstalls = mcpInstalls
        self.canToggleMcp = canToggleMcp
        self.mcpBusyInstallIds = mcpBusyInstallIds
        self.mcpError = mcpError
        self.sessionScope = sessionScope
        self.estopActive = estopActive
        self.hostMode = hostMode
        self.browserCapabilities = browserCapabilities
        self.routines = routines
        self.routineBusyIds = routineBusyIds
        self.routineError = routineError
        self.botToggleBusy = botToggleBusy
        self.botToggleError = botToggleError
        self.workflowRuns = workflowRuns
        self.handoffsByRunId = handoffsByRunId
        self.workflowBusyRunIds = workflowBusyRunIds
        self.workflowError = workflowError
        self.onToggleMcp = onToggleMcp
        self.onToggleBotState = onToggleBotState
        self.onToggleRoutine = onToggleRoutine
        self.onCompleteHandoff = onCompleteHandoff
        self.onLoadScreenshot = onLoadScreenshot
        self.onResolveBrowserWall = onResolveBrowserWall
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
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                    Spacer(minLength: 0)
                    CardStateBadge(state: state.activeInterrupt != nil ? .needsYou : (state.isRunning ? .working : .idle))
                }

                if let botSummary {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            KindTag(UserFacingCopy.botRoleLabelKo(botSummary.role))
                            KindTag("확인 기준 · \(botSummary.approvalMode.labelKo)")
                            if browserCapabilities.readEnabled {
                                KindTag(browserCapabilities.statusLabelKo)
                            }
                        }
                    }

                    // BP-5: Installed bot pause/resume control
                    botStateControlSection(botSummary, palette: palette)
                }

                // BB-6: Built-in browser activity card
                let mergedBrowserActivity = BotBrowserActivityState(
                    capabilities: browserCapabilities,
                    steps: state.browserActivity.steps,
                    latestScreenshot: state.browserActivity.latestScreenshot,
                    wallAlert: state.browserActivity.wallAlert,
                    webExtracts: state.browserActivity.webExtracts
                )
                if browserCapabilities.readEnabled || mergedBrowserActivity.hasActivity {
                    BotBrowserCardView(
                        botId: botId,
                        activity: mergedBrowserActivity,
                        canResolveWall: MobileBotActionGate.canResolveBrowserWall(scope: sessionScope, estopActive: estopActive),
                        loadScreenshot: onLoadScreenshot,
                        onResolveWall: onResolveBrowserWall
                    )
                }

                if let interrupt = state.activeInterrupt {
                    RefusalNoticeBanner(title: UserFacingCopy.needsConfirmationLabel, detail: interrupt.reason)
                }
                if let promptError {
                    RefusalNoticeBanner(title: "지시를 보내지 못했습니다", detail: promptError)
                }
                if let runError = state.lastRunError {
                    RefusalNoticeBanner(title: "작업 오류", detail: runError)
                }

                ForEach(state.activeSteps, id: \.self) { step in
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text(step).font(AgentFlowFont.xxs).foregroundStyle(palette.fg)
                    }
                }

                ForEach(state.messages) { message in
                    BotProseCard(agentName: botName, text: message.text)
                }

                ForEach(state.activities) { activity in
                    if let block = GenUiActivityMapper.block(from: activity, agentName: botName) {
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
                            InlineNotice(tone: .done, icon: "checkmark", title: "확인 요청이 생성되었습니다", detail: "확인이 끝나기 전에는 아무것도 실행되지 않습니다.")
                            Button("확인하러 가기") { onOpenApproval(approvalId) }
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
                            Text(tool.name).font(AgentFlowFont.xxs.weight(.semibold)).foregroundStyle(palette.fg)
                            Spacer(minLength: 0)
                            Text(tool.isFinished ? "완료" : "실행 중")
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(tool.isFinished ? palette.done : palette.running)
                        }
                        if let result = tool.resultContent {
                            Text(result).font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()
                }

                if !deliverables.isEmpty {
                    SectionHeading(text: "최근 결과")
                    ForEach(deliverables) { receipt in
                        HStack(spacing: AgentFlowSpace.u2) {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(receipt.primaryActionLabelKo)
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                if let sealedAt = receipt.sealedAt {
                                    Text(RelativeAge.label(from: sealedAt, now: Date()))
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg3)
                                }
                            }
                            Spacer(minLength: 0)
                            KindTag(receipt.primaryActionLabelKo)
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()
                    }
                }

                if hasPendingApproval {
                    Button("대기 중인 확인 보기", action: onOpenApprovals)
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                }

                // WF-5: Bot Schedules/Routines
                botRoutinesSection(palette: palette)

                // WF-5: Active Workflow Runs & Handoff Approval
                workflowRunsSection(palette: palette)

                if !mcpInstalls.isEmpty || mcpError != nil {
                    SectionHeading(text: "연결된 MCP 도구")
                    if let mcpError {
                        RefusalNoticeBanner(title: "MCP 연결 변경 실패", detail: mcpError)
                    }
                    VStack(spacing: AgentFlowSpace.u2) {
                        ForEach(mcpInstalls) { install in
                            let attached = install.isAttached(toBot: botId)
                            let busy = mcpBusyInstallIds.contains(install.installId)
                            HStack(spacing: AgentFlowSpace.u2) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(install.titleKo)
                                        .font(AgentFlowFont.ui.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                    Text("\(install.transport) · \(install.healthLabelKo)")
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg3)
                                }
                                Spacer(minLength: 0)
                                Toggle(install.titleKo, isOn: Binding(
                                    get: { attached },
                                    set: { next in
                                        onToggleMcp?(install.installId, next)
                                    }
                                ))
                                .labelsHidden()
                                .tint(palette.action)
                                .disabled(!canToggleMcp || busy || onToggleMcp == nil)
                            }
                            .padding(AgentFlowSpace.u3)
                            .agentFlowCard()
                        }
                        if !canToggleMcp {
                            Text("읽기 전용 기기에서는 MCP 연결을 변경할 수 없습니다.")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                        }
                    }
                }

                DisclosureGroup(isExpanded: $diagnosticsExpanded) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("봇 ID: \(botId)").font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg2)
                        if let runId {
                            Text("작업 ID: \(runId)").font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg2)
                        }
                        if let botSummary {
                            Text("정책 세대: \(botSummary.policyEpoch)").font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg2)
                        }
                        ForEach(deliverables) { receipt in
                            Text("산출물 \(receipt.id) · sha \(String(receipt.artifactSha256.prefix(12)))")
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg3)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.top, 4)
                } label: {
                    Text(UserFacingCopy.diagnosticsSectionTitle)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                }
                .tint(palette.fg3)
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .scrollDismissesKeyboard(.immediately)
        .screenBackground(palette)
        .navigationTitle(botName)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .safeAreaInset(edge: .bottom, spacing: 0) {
            HStack(spacing: AgentFlowSpace.u2) {
                TextField("\(botName)에게 말하기", text: $draft)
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
            .padding(.top, AgentFlowSpace.u2)
            .padding(.bottom, AgentFlowSpace.u3)
            .background(palette.s2, ignoresSafeAreaEdges: .bottom)
            .overlay(alignment: .top) {
                Rectangle().fill(palette.line2).frame(height: 0.5)
            }
        }
        .onChange(of: state.isRunning) { wasRunning, isRunning in
            guard wasRunning, !isRunning, DevicePreferences.readAloud(),
                  let last = viewModel.sessionState.messages.last?.text else { return }
            SpeechReader.shared.speak(last)
        }
        .onAppear { viewModel.connect(botId: botId, runId: runId) }
        .onChange(of: runId) { _, nextRunId in
            viewModel.connect(botId: botId, runId: nextRunId)
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active {
                viewModel.reconnect()
            }
        }
        .onDisappear {
            viewModel.disconnect()
            SpeechReader.shared.stop()
        }
    }

    private func connectionLabel(_ status: AgUiStreamConnectionStatus) -> String {
        switch status {
        case .disconnected: return "연결 끊김"
        case .connecting: return "연결 중"
        case .connected: return "연결됨"
        case .reconnecting(let attempt): return "다시 연결 중… (\(attempt)회)"
        case .failed(let message): return "연결 실패 · \(message)"
        }
    }

    @ViewBuilder
    private func botStateControlSection(_ botSummary: BotSummary, palette: AgentFlowPalette) -> some View {
        let isPaused = botSummary.state == .paused
        let canToggle = MobileBotActionGate.canToggleBotState(scope: sessionScope, estopActive: estopActive)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if let botToggleError {
                RefusalNoticeBanner(title: "봇 상태를 바꾸지 못했습니다", detail: botToggleError)
            }
            if estopActive {
                InlineNotice(
                    tone: .failed,
                    icon: "hand.raised.fill",
                    title: "\(UserFacingCopy.globalHaltLabel) 적용 중",
                    detail: "전체 봇 멈춤이 켜져 있어 개별 봇을 다시 켤 수 없습니다."
                )
            }
            if let onToggleBotState {
                Button {
                    onToggleBotState(isPaused)
                } label: {
                    Text(botToggleBusy ? "처리 중…" : (isPaused ? UserFacingCopy.resumeBotLabel : UserFacingCopy.pauseThisBotLabel))
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(!canToggle || botToggleBusy)
                .accessibilityIdentifier("bot-pause-resume-button")
            }
        }
    }

    @ViewBuilder
    private func botRoutinesSection(palette: AgentFlowPalette) -> some View {
        let canReadonlyHide = sessionScope == .readonly
        if !routines.isEmpty || routineError != nil {
            SectionHeading(text: "스케줄")
            if let routineError {
                RefusalNoticeBanner(title: "스케줄 상태를 바꾸지 못했습니다", detail: routineError)
            }
            if hostMode == .bootHold {
                InlineNotice(
                    tone: .needs,
                    icon: "pause.circle",
                    title: "재개 대기 중 · 자동 스케줄 보류",
                    detail: "호스트를 재개하기 전에는 스케줄이 자동으로 실행되지 않습니다."
                )
                .accessibilityIdentifier("bot-routines-boothold-notice")
            }
            ForEach(routines) { routine in
                let busy = routineBusyIds.contains(routine.routineId)
                let canToggle = MobileBotActionGate.canToggleBotRoutine(
                    scope: sessionScope,
                    estopActive: estopActive,
                    hostMode: hostMode,
                    currentlyPaused: routine.isPaused
                )
                HStack(spacing: AgentFlowSpace.u3) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(routine.displayTitleKo)
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        HStack(spacing: 6) {
                            Text(routine.statusLabelKo)
                                .font(AgentFlowFont.xxxs.weight(.semibold))
                                .foregroundStyle(palette.badgeTextColor(for: routine.statusTone, isDark: colorScheme == .dark))
                            if let nextRun = routine.nextRunDate {
                                Text("다음: \(nextRun.formatted(date: .abbreviated, time: .shortened))")
                                    .font(AgentFlowFont.monoXxs)
                                    .foregroundStyle(palette.fg3)
                            } else if let cron = routine.cron, !cron.isEmpty {
                                Text(cron)
                                    .font(AgentFlowFont.monoXxs)
                                    .foregroundStyle(palette.fg3)
                            }
                        }
                    }
                    Spacer(minLength: 0)
                    if !canReadonlyHide, let onToggleRoutine {
                        Button(busy ? "변경 중" : (routine.isPaused ? UserFacingCopy.resumeBotLabel : "일시 멈춤")) {
                            onToggleRoutine(routine.routineId, !routine.isPaused)
                        }
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .padding(.horizontal, 10)
                        .frame(minHeight: 36)
                        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.s2))
                        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line2, lineWidth: 1))
                        .disabled(!canToggle || busy)
                        .opacity(canToggle && !busy ? 1.0 : 0.36)
                        .accessibilityIdentifier("bot-routine-toggle-\(routine.routineId)")
                    }
                }
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()
            }
            Text(UserFacingCopy.scheduleDesktopOnlyNotice)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
        }
    }

    @ViewBuilder
    private func workflowRunsSection(palette: AgentFlowPalette) -> some View {
        let botWorkflows = workflowRuns.filter { $0.botId == botId }
        if !botWorkflows.isEmpty || workflowError != nil {
            SectionHeading(text: "워크플로우 실행")
            if let workflowError {
                RefusalNoticeBanner(title: "워크플로우를 처리하지 못했습니다", detail: workflowError)
            }
            ForEach(botWorkflows) { run in
                let handoffs = (handoffsByRunId[run.workflowRunId] ?? []).filter(\.isActionable)
                let isBusy = workflowBusyRunIds.contains(run.workflowRunId)
                let canResolve = MobileBotActionGate.canResolveWorkflowHandoff(
                    scope: sessionScope,
                    estopActive: estopActive,
                    hostMode: hostMode
                )
                let progress = Double(run.displayStepNumber) / Double(max(1, run.stepCount))
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    HStack {
                        Text(run.workflowId)
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        Text(run.status.labelKo)
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.badgeTextColor(for: run.status.tone, isDark: colorScheme == .dark))
                            .padding(.horizontal, 8)
                            .padding(.vertical, 3)
                            .background(Capsule(style: .continuous).fill(palette.color(for: run.status.tone).opacity(0.15)))
                    }
                    HStack(spacing: AgentFlowSpace.u2) {
                        ProgressView(value: min(1.0, max(0.0, progress)))
                            .tint(palette.color(for: run.status.tone))
                        Text(run.stepProgressLabel)
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(palette.fg3)
                    }

                    if run.status.requiresHandoffAttention {
                        if let handoff = handoffs.first {
                            if let goal = handoff.goalText, !goal.isEmpty {
                                Text(goal)
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg2)
                            }
                            if let onCompleteHandoff {
                                HStack(spacing: AgentFlowSpace.u2) {
                                    Button {
                                        onCompleteHandoff(run.workflowRunId, handoff.handoffId, .approve, nil)
                                    } label: {
                                        Text(isBusy ? "처리 중…" : UserFacingCopy.approveLabel).frame(maxWidth: .infinity)
                                    }
                                    .buttonStyle(AchromaticPrimaryButtonStyle())
                                    .disabled(!canResolve || isBusy)
                                    .accessibilityIdentifier("workflow-handoff-approve-\(run.workflowRunId)")

                                    Button {
                                        onCompleteHandoff(run.workflowRunId, handoff.handoffId, .deny, nil)
                                    } label: {
                                        Text(UserFacingCopy.denyLabel).frame(maxWidth: .infinity)
                                    }
                                    .buttonStyle(DangerButtonStyle())
                                    .disabled(!canResolve || isBusy)
                                    .accessibilityIdentifier("workflow-handoff-deny-\(run.workflowRunId)")
                                }
                            }
                        } else {
                            Button("확인 화면 열기", action: onOpenApprovals)
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                        }
                    }
                }
                .padding(AgentFlowSpace.u3)
                .agentFlowCard(borderColor: run.status.requiresHandoffAttention ? palette.needs.opacity(0.42) : nil)
            }
        }
    }
}
