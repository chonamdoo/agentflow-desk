import AgentFlowAGUI
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct ProjectSessionView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.composerUsageSource) private var usageSource
    @State private var checkUsage = CompletionCheckUsageReading()
    private let sessionId: String
    private let projectName: String
    private let initialTitle: String
    private let store: ProjectSessionStore
    private let modelRepository: (any ComposerModelRepository)?
    private let realtimeClient: (any RoomRealtimeClient)?
    private let cachedSession: ProjectSessionSummary?
    private let sessionScope: MobileScope?
    private let estopActive: Bool
    private let hostMode: HostMode?
    private let hostId: String?
    private let projectId: String?
    private let workItemsAuthContextKey: String?
    private let workItemsRepository: (any SessionWorkItemsRepository)?
    private let projectsStore: ProjectsStore?
    private let connectionStore: ConnectionStore?
    private let recallClient: (any ConversationRecallClientProtocol)?
    var workTasks: WorkTasksUi?
    @FocusState private var composerFocused: Bool

    public init(
        sessionId: String,
        projectName: String,
        initialTitle: String,
        store: ProjectSessionStore,
        modelRepository: (any ComposerModelRepository)? = nil,
        realtimeClient: (any RoomRealtimeClient)? = nil,
        cachedSession: ProjectSessionSummary? = nil,
        sessionScope: MobileScope? = .standard,
        estopActive: Bool = false,
        hostMode: HostMode? = nil,
        hostId: String? = nil,
        projectId: String? = nil,
        workItemsAuthContextKey: String? = nil,
        workItemsRepository: (any SessionWorkItemsRepository)? = nil,
        projectsStore: ProjectsStore? = nil,
        connectionStore: ConnectionStore? = nil,
        recallClient: (any ConversationRecallClientProtocol)? = nil
    ) {
        self.sessionId = sessionId
        self.projectName = projectName
        self.initialTitle = initialTitle
        self.store = store
        self.modelRepository = modelRepository
        self.realtimeClient = realtimeClient
        self.cachedSession = cachedSession
        self.sessionScope = sessionScope
        self.estopActive = estopActive
        self.hostMode = hostMode
        self.hostId = hostId
        self.projectId = projectId
        self.workItemsAuthContextKey = workItemsAuthContextKey
        self.workItemsRepository = workItemsRepository
        self.projectsStore = projectsStore
        self.connectionStore = connectionStore
        self.recallClient = recallClient
    }

    var openMovedSession: ((String) -> Void)?

    private var focus: TranscriptFocus?

    func focusing(_ focus: TranscriptFocus) -> ProjectSessionView {
        var view = self
        view.focus = focus
        return view
    }

    @State private var submittedChoiceBlockIds: Set<String> = []
    @State private var pendingChoiceBlockId: String?
    @State private var workItemsRefreshToken: UInt64 = 0
    @State private var showRecallSearch = false
    @State private var isVerifyingQuotes = false
    @State private var choosingMaterial = false

    private var sessionProjectId: String? {
        projectId ?? (store.state.session ?? cachedSession)?.projectId
    }

    private var openedSession: ProjectSessionSummary? {
        (store.state.sessionId == sessionId ? store.state.session : nil) ?? cachedSession
    }

    private var pmSessionId: String? {
        guard workTasks != nil, let session = openedSession else { return nil }
        return session.parentSessionId ?? (session.role == "pm" ? sessionId : nil)
    }

    private var workTaskBoard: WorkTaskBoard? {
        guard let workTasks, let pmSessionId else { return nil }
        return workTasks.model.board(for: workTasks.binding(pmSessionId: pmSessionId))
    }

    private var assignedTask: WorkTask? {
        workTaskBoard?.tasks.first { $0.sessionId == sessionId }
    }

    private var resumeBlockedReason: String? {
        WorkTaskList.resumeBlockedReason(sessionScope: sessionScope, estopActive: estopActive, hostMode: hostMode)
    }

    private var workTasksKey: String {
        "\(workTasks?.contextKey ?? "-")|\(pmSessionId ?? "-")|\(openedSession != nil)|\(scenePhase == .active)"
    }

    private var isConnected: Bool {
        let offline = connectionStore.map {
            $0.state.activeProfile == nil
                || $0.state.requiresRepair
                || ($0.state.health == nil && !$0.state.isCheckingHealth && $0.state.errorMessage != nil)
        } ?? false
        return !offline && !store.state.isOffline
    }

    private var materialAccess: ComposerMaterialAccess? {
        guard let projectsStore, let connectionStore, sessionProjectId?.isEmpty == false else { return nil }
        return ComposerMaterialAccess(
            projects: projectsStore,
            connection: connectionStore.state,
            estopActive: estopActive,
            onAttach: { store.send(.attachMaterial($0)) }
        )
    }

    private var openMaterialPicker: (() -> Void)? {
        guard canCompose, materialAccess?.canAttach == true else { return nil }
        return {
            composerFocused = false
            choosingMaterial = true
        }
    }

    private var isArchived: Bool {
        openedSession?.isArchived == true
    }

    private var checkUsageRequest: CompletionCheckUsageRequest {
        let isOpen = store.state.sessionId == sessionId
            && projectsStore?.state.serverCapabilities.supportsCompletionChecks == true
        return CompletionCheckUsageRequest(
            source: usageSource,
            sessionId: sessionId,
            checks: isOpen ? store.state.completionChecks : []
        )
    }

    private var canCompose: Bool {
        sessionScope != .readonly
            && !estopActive
            && hostMode != .quarantine
            && hostMode != .adopting
    }

    public var body: some View {
        ScrollViewReader { proxy in
            conversation.modifier(SearchHitScroll(
                focus: focus,
                proxy: proxy,
                isShown: store.state.messages.contains { $0.id == focus?.anchorMessageId }
            ))
        }
    }

    @ViewBuilder
    private var conversation: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = store.state
        let session = state.session ?? cachedSession
        let resolvedTitle = session?.title.isEmpty == false ? session!.title : initialTitle

        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if state.sessionId == sessionId, state.isUnavailable {
                    ConversationUnavailableNotice {
                        store.send(.forceRefresh)
                        workItemsRefreshToken &+= 1
                    }
                } else if let workTasks, let workTaskBoard, let assignedTask {
                    AssignedWorkTask(ui: workTasks, board: workTaskBoard, task: assignedTask, resumeBlockedReason: resumeBlockedReason,
                                     blockedReason: questionBlockedReason(state, isConnected: isConnected),
                                     onSettled: { store.send(.forceRefresh) }) {
                        questionCard($0, state: state, isConnected: isConnected, expires: false)
                    }
                }
                if focus?.hasEarlierTurns == true { SearchHitWindowLine() }
                AgentFlowWrapLayout(spacing: AgentFlowLegacySpace.v7) {
                    StatusPill(
                        text: session?.statusLabelKo ?? "대기",
                        tone: session?.statusTone ?? .idle
                    )
                    if let linkedCardState = session?.linkedCardState {
                        CardStateBadge(state: linkedCardState)
                    }
                    if let provider = session?.provider {
                        KindTag(ComposerModelFormatters.providerDisplayName(provider))
                    }
                    if let model = session?.model {
                        KindTag(model)
                    }
                }

                if workItemsRepository != nil {
                    SessionWorkItemsSectionView(
                        sessionId: sessionId,
                        hostId: hostId,
                        authContextKey: workItemsAuthContextKey,
                        canMutate: SessionWorkItemsPolicy.canMutate(
                            scope: sessionScope,
                            estopActive: estopActive,
                            hostMode: hostMode,
                            isConnected: hostId != nil
                        ) && !isArchived,
                        refreshTrigger: workItemsRefreshToken,
                        repository: workItemsRepository
                    )
                }

                if !state.reportedTodoLists.isEmpty || !state.observedSubagents.isEmpty {
                    let connectionAllowsControl = connectionStore.map {
                        $0.state.activeProfile != nil && !$0.state.requiresRepair
                    } ?? true
                    SessionProgressObservationCard(
                        reportedTodoLists: state.reportedTodoLists,
                        observedSubagents: state.observedSubagents,
                        subagentStopPhases: state.subagentStopPhases,
                        canStopSubagent: { child in
                            state.canStopSubagent(
                                child,
                                sessionScope: sessionScope,
                                estopActive: estopActive,
                                hostMode: hostMode,
                                connectionAllowsControl: connectionAllowsControl
                            )
                        },
                        onStopSubagent: { child in
                            store.send(
                                .stopSubagent(
                                    itemId: child.id,
                                    sessionScope: sessionScope,
                                    estopActive: estopActive,
                                    hostMode: hostMode,
                                    connectionAllowsControl: connectionAllowsControl
                                )
                            )
                        }
                    )
                }

                if let errorMessage = state.errorMessage {
                    RefusalNoticeBanner(title: "대화를 불러오지 못했습니다", detail: errorMessage)
                    if state.messages.isEmpty {
                        Button("다시 시도") {
                            store.send(.refresh)
                            workItemsRefreshToken &+= 1
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                    }
                }

                if state.isLoading && state.messages.isEmpty {
                    ProgressView()
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, AgentFlowSpace.u6)
                } else if state.messages.isEmpty && state.userQuestions.isEmpty && state.errorMessage == nil && !state.isUnavailable {
                    EmptyStateCard(
                        title: "아직 대화 내용이 없습니다",
                        detail: isArchived
                            ? "주고받은 말 없이 보관한 대화예요."
                            : "아래 입력창에서 메시지를 보내 대화를 이어갈 수 있습니다."
                    )
                }

                let choiceSession = state.session ?? cachedSession
                let choiceTurnInFlight = state.isTurnInFlight || (state.session == nil && cachedSession?.isActiveTurn == true)
                let connectionOffline = connectionStore.map {
                    $0.state.activeProfile == nil
                        || $0.state.requiresRepair
                        || ($0.state.health == nil && !$0.state.isCheckingHealth && $0.state.errorMessage != nil)
                } ?? false
                let disconnected = connectionOffline || state.isOffline
                let choiceBlocked = disconnected || sessionScope == nil || choiceSession?.isArchived == true || choiceTurnInFlight || state.isSendBusy || state.isAwaitingReply
                let lastAssistantOffset = state.messages.lastIndex { $0.role == .assistant }
                let usageRequest = checkUsageRequest
                let completionChecks = CompletionCheckPlacement(
                    checks: checkUsage.applied(to: state.completionChecks, for: usageRequest),
                    returns: state.automaticReturns,
                    messageIds: state.messages.map(\.id),
                    isOpen: projectsStore?.state.serverCapabilities.supportsCompletionChecks == true
                )
                CompletionCheckList(entries: completionChecks.leading)
                questionCards(after: nil, state: state, isConnected: !disconnected)
                ForEach(Array(state.messages.enumerated()), id: \.element.id) { offset, message in
                    let isLatest = offset == lastAssistantOffset && !state.messages[(offset + 1)...].contains { $0.role == .user && $0.delivery == .sent }
                    if message.id == focus?.resumesAtMessageId { SearchHitGapLine() }
                    messageCard(
                        message,
                        palette: palette,
                        canChoose: isLatest && canCompose && !choiceBlocked,
                        draft: canCompose && choiceSession?.isArchived != true ? state.composerText : nil
                    )
                    .modifier(SearchHitAnchor(messageId: message.id, focus: focus))
                    CompletionCheckList(entries: completionChecks.after(message.id))
                    questionCards(after: message.id, state: state, isConnected: !disconnected)
                }
                CompletionCheckList(entries: completionChecks.trailing)

                let isTurnInFlight = state.isTurnInFlight
                    || (state.session == nil && cachedSession?.isActiveTurn == true)
                if state.isSendBusy {
                    let uploadLabel = state.sendingAttachmentCount > 0
                        ? "파일 전송 중… (\(state.sendingAttachmentCount)개)"
                        : "메시지 전송 중…"
                    HStack(spacing: AgentFlowSpace.u2) {
                        ProgressView()
                        Text(uploadLabel)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                } else if isTurnInFlight {
                    TimelineView(.periodic(from: .now, by: 1.0)) { context in
                        let fallbackStart = state.messages.lastSent?.role == .user
                            ? state.messages.lastSent?.createdAt
                            : nil
                        let start = state.turnStartedAt ?? fallbackStart ?? context.date
                        let secs = max(0, Int(context.date.timeIntervalSince(start)))
                        let elapsed = secs < 60 ? "\(secs)초" : "\(secs / 60)분 \(secs % 60)초"
                        let baseLabel = state.userQuestions.contains(where: state.acceptsQuestionInput)
                            ? "답을 기다리고 있습니다…"
                            : state.liveProgressLabel?.isEmpty == false
                                ? state.liveProgressLabel!
                                : "응답을 생성하고 있습니다…"
                        HStack(spacing: AgentFlowSpace.u2) {
                            ProgressView()
                            Text(secs > 0 ? "\(baseLabel) · \(elapsed)" : baseLabel)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()
                    }
                }

                MovedSessionCard(destination: state.movedToBySessionId[sessionId], open: openMovedSession)
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u3)
            .padding(.bottom, AgentFlowSpace.u4)
            #if os(iOS)
            .background(ChatBottomAnchor(
                snapToBottomToken: state.nextSendToken,
                isEnabled: focus?.followsLatest(sendToken: state.nextSendToken) ?? true
            ))
            #endif
        }
        .refreshable {
            store.send(.forceRefresh)
            workItemsRefreshToken &+= 1
        }
        .scrollDismissesKeyboard(.immediately)
        .screenBackground(palette)
        .modifier(ReadFinishedAnswers(moment: .session(
            hostId: hostId, sessionId: sessionId, state: state, cached: cachedSession
        )))
        .navigationTitle(resolvedTitle)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .safeAreaInset(edge: .top, spacing: 0) {
            if let focus { SearchHitNotice(focus: focus) }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            VStack(spacing: 0) {
                if let workTasks, let pmSessionId, workTasks.model.binding == workTasks.binding(pmSessionId: pmSessionId) {
                    WorkTasksUnavailable(model: workTasks.model)
                        .padding(.horizontal, AgentFlowSpace.u4)
                }
                if let workTasks, let workTaskBoard, workTaskBoard.isShown {
                    WorkTasksStrip(ui: workTasks, board: workTaskBoard, currentSessionId: sessionId, resumeBlockedReason: resumeBlockedReason)
                }
                composerBar(state: state, palette: palette)
            }
        }
        .task(id: workTasksKey) {
            guard let workTasks, scenePhase == .active, openedSession != nil else { return }
            workTasks.model.bind(
                pmSessionId.map(workTasks.binding(pmSessionId:)), repository: workTasks.repository, viewing: sessionId
            )
        }
        .onChange(of: TaskQuestionKey(sessionId: state.sessionId, question: assignedTask?.request?.question), initial: true) { _, key in
            guard key.sessionId == sessionId, store.state.taskQuestion != key.question else { return }
            store.send(.setTaskQuestion(key.question))
        }
        .onChange(of: state.taskQuestion.flatMap { state.questionPhases[$0.requestId] }) { _, phase in
            switch phase {
            case .sent, .closed: workTasks?.model.refresh()
            case .sending, .failed, nil: break
            }
        }
        .onAppear {
            store.send(.open(sessionId: sessionId, projectName: projectName, cachedSession: cachedSession))
        }
        .modifier(FollowMovedSession(store: store, sessionId: sessionId, open: openMovedSession))
        .onChange(of: state.confirmedChoiceCount) { _, _ in
            if let pending = pendingChoiceBlockId { submittedChoiceBlockIds.insert(pending) }
            pendingChoiceBlockId = nil
        }
        .onChange(of: scenePhase) { oldPhase, newPhase in
            Self.handleScenePhaseChange(from: oldPhase, to: newPhase, store: store) {
                workItemsRefreshToken &+= 1
            }
        }
        .onChange(of: hostId) { _, _ in
            showRecallSearch = false
            isVerifyingQuotes = false
            store.send(.clearSubagentControls)
        }
        .sheet(isPresented: $showRecallSearch) {
            if let projectsStore, let connectionStore {
                let resolvedProjectId = projectId ?? (store.state.session ?? cachedSession)?.projectId
                TranscriptSearch(
                    store: projectsStore,
                    connection: connectionStore,
                    initialProjectId: resolvedProjectId,
                    initialOwnerOnly: true,
                    recallClientOverride: recallClient,
                    onQuoteOnce: { source in
                        guard let currentHostId = hostId ?? connectionStore.state.activeProfile?.id else { return }
                        store.send(.attachQuote(AttachedQuoteDraft(source: source, hostId: currentHostId)))
                    },
                    open: { _, _ in
                        showRecallSearch = false
                    }
                )
            }
        }
        .task(id: "\(sessionId)-\(scenePhase == .active)-\(state.isTurnInFlight || (state.session == nil && cachedSession?.isActiveTurn == true))") {
            guard scenePhase == .active else { return }
            await Self.runSyncLoop(
                sessionId: sessionId,
                store: store,
                cachedSession: cachedSession,
                onRefresh: {
                    workItemsRefreshToken &+= 1
                }
            )
        }
        .task(id: checkUsageRequest) { await checkUsage.read(checkUsageRequest, from: usageSource) }
        .task(id: "rt-\(sessionId)-\(scenePhase == .active)") {
            guard scenePhase == .active, let realtimeClient else { return }
            for await event in realtimeClient.streamSessionEvents(sessionId: sessionId) {
                if Task.isCancelled { break }
                switch event {
                case .workTasksUpdated(let pmSessionId, let revision):
                    workTasks?.model.receive(sessionId: pmSessionId, revision: revision)
                case .resync:
                    workTasks?.model.refresh()
                default:
                    break
                }
                Self.handleRealtimeEvent(event, store: store) {
                    workItemsRefreshToken &+= 1
                }
            }
        }
    }

    @MainActor
    public static func handleScenePhaseChange(
        from oldPhase: ScenePhase,
        to newPhase: ScenePhase,
        store: ProjectSessionStore,
        onRefresh: (@MainActor () -> Void)? = nil
    ) {
        if newPhase != .active {
            store.send(.clearSubagentControls)
            return
        }
        guard oldPhase != .active else { return }
        store.send(.forceRefresh)
        onRefresh?()
    }

    @MainActor
    public static func handleRealtimeEvent(
        _ event: DeskSessionEvent,
        store: ProjectSessionStore,
        onRefresh: (@MainActor () -> Void)? = nil
    ) {
        switch event {
        case .progress(_, let turnId, let label):
            store.send(.realtimeProgress(turnId: turnId, label: label))
        case .terminal(_, let turnId):
            store.send(.realtimeTerminal(turnId: turnId))
            onRefresh?()
        case .resync:
            store.send(.realtimeResync)
            onRefresh?()
        case .subagentUpdated(let eventSessionId, let subagent):
            store.send(.realtimeSubagentUpdated(sessionId: eventSessionId, subagent: subagent))
        case .disconnected(let eventSessionId):
            store.send(.realtimeDisconnected(sessionId: eventSessionId))
        case .workTasksUpdated:
            break
        }
    }

    @MainActor
    public static func runSyncLoop(
        sessionId: String,
        store: ProjectSessionStore,
        cachedSession: ProjectSessionSummary?,
        policy: ProjectSessionPollPolicy = .default,
        sleep: @escaping @Sendable (TimeInterval) async throws -> Void = { seconds in
            try await Task.sleep(for: .seconds(seconds))
        },
        onRefresh: (@MainActor () -> Void)? = nil
    ) async {
        var activePolls = 0
        while !Task.isCancelled {
            let matchesSession = store.state.sessionId == sessionId
            let currentSession = matchesSession ? (store.state.session ?? cachedSession) : cachedSession
            let isActiveTurn = (currentSession?.isActiveTurn == true)
                || (matchesSession && store.state.isTurnInFlight)
            let step = policy.nextStep(isActiveTurn: isActiveTurn, activePolls: activePolls)
            activePolls = step.nextActivePolls
            do {
                try await sleep(step.delaySeconds)
            } catch {
                break
            }
            if Task.isCancelled { break }
            if store.state.sessionId.isEmpty { continue }
            guard store.state.sessionId == sessionId else { break }
            if !store.state.isLoading && !store.state.isFetching {
                store.send(.refresh)
                onRefresh?()
            }
        }
    }

    private func questionCards(after messageId: String?, state: ProjectSessionState, isConnected: Bool) -> some View {
        ForEach(state.userQuestions.filter { $0.precedingMessageId == messageId }) { item in
            questionCard(item, state: state, isConnected: isConnected, expires: true)
        }
    }

    private func questionBlockedReason(_ state: ProjectSessionState, isConnected: Bool) -> String? {
        SessionQuestionCard.blockedReason(
            sessionScope: sessionScope,
            isConnected: isConnected,
            estopActive: estopActive,
            hostMode: hostMode,
            isArchived: state.session?.isArchived == true
        )
    }

    private func questionCard(
        _ item: SessionUserQuestion, state: ProjectSessionState, isConnected: Bool, expires: Bool
    ) -> SessionQuestionCard {
        SessionQuestionCard(
            item: item,
            draft: state.questionDrafts[item.requestId] ?? SessionQuestionDraft(),
            phase: state.questionPhases[item.requestId],
            blockedReason: questionBlockedReason(state, isConnected: isConnected),
            expires: expires,
            send: { store.send($0) }
        )
    }

    @ViewBuilder
    private func messageCard(_ message: ProjectSessionMessage, palette: AgentFlowPalette, canChoose: Bool, draft: String?) -> some View {
        if message.role == .user {
            VStack(alignment: .trailing, spacing: AgentFlowSpace.u1) {
                Text(message.content)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg)
                    .textSelection(.enabled)
                    .padding(.horizontal, AgentFlowSpace.u3_5)
                    .padding(.vertical, AgentFlowSpace.u2_5)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
                            .fill(palette.s2)
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
                            .strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline)
                    )
                if let notice = message.unsentNotice {
                    Text(notice)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .accessibilityIdentifier("message-unsent-" + message.id)
                }
                if let draft, let unsent = message.returnableText {
                    Button("입력창에 넣기") {
                        store.send(.updateComposer(ProjectSessionMessage.returnedDraft(draft, unsent: unsent)))
                        composerFocused = true
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .fixedSize(horizontal: true, vertical: false)
                    .disabled(store.state.isSending)
                    .accessibilityIdentifier("message-return-" + message.id)
                }
            }
            .padding(.leading, AgentFlowSpace.u7)
            .frame(maxWidth: .infinity, alignment: .trailing)
        } else if message.isError {
            if !message.work.isEmpty { SessionWorkCardView(rows: message.work) }
            RefusalNoticeBanner(title: "실행 오류", detail: message.content)
        } else if message.content.isEmpty && !message.work.isEmpty {
            SessionWorkCardView(rows: message.work)
        } else {
            if !message.work.isEmpty { SessionWorkCardView(rows: message.work) }
            let coreBlocks = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: message.genuiBlocksJson, agentName: "어시스턴트")
            let segments = MarkdownBlockParser.splitting(message.content, replacingA2UiFences: Set(coreBlocks.map(\.fenceIndex)))
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                HStack {
                    Text("어시스턴트")
                        .font(AgentFlowFont.monoXxs)
                        .foregroundStyle(palette.fg3)
                    Spacer(minLength: 0)
                    if !message.content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        CopyTextButton(text: message.content)
                    }
                }
                ForEach(Array(segments.enumerated()), id: \.offset) { _, segment in
                    switch segment {
                    case .text(let text):
                        MarkdownText(
                            text,
                            font: AgentFlowFont.ui,
                            color: palette.fg,
                            lineSpacing: AgentFlowSpace.u1
                        )
                        .textSelection(.enabled)
                    case .fence(let fenceIndex):
                        if let core = coreBlocks.first(where: { $0.fenceIndex == fenceIndex }) {
                            coreBlockView(core, messageId: message.id, canChoose: canChoose)
                        }
                    }
                }
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .agentFlowCard()
        }
    }

    @ViewBuilder
    private func coreBlockView(_ core: CoreGenUiBlock, messageId: String, canChoose: Bool) -> some View {
        let active = canChoose && !submittedChoiceBlockIds.contains(messageId)
        let enabled = active && (core.isSelectable || core.canSubmitForm)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            GenUiFrameView(
                block: core.block,
                isSubmitted: !enabled,
                onSubmitForReview: { values in
                    guard active, let text = core.formMessage(values: values) else { return }
                    pendingChoiceBlockId = messageId
                    store.send(.submitChoice(text))
                },
                onSelectChoice: core.isSelectable && active ? { optionId in
                    guard let option = core.selectableOption(id: optionId) else { return }
                    pendingChoiceBlockId = messageId
                    store.send(.submitChoice(option.title))
                } : nil,
                sessionInput: !core.block.isSubmitted
            )
            .id(messageId + ":" + core.block.id)
        }
    }

    @ViewBuilder
    private func composerBar(state: ProjectSessionState, palette: AgentFlowPalette) -> some View {
        let trimmed = state.composerText.trimmingCharacters(in: .whitespacesAndNewlines)
        let canSend = canCompose && !state.isSendBusy && (!trimmed.isEmpty || !state.attachments.isEmpty)

        if !canCompose || isArchived {
            let notice = estopActive
                ? "전체 정지 중에는 메시지를 보낼 수 없습니다."
                : (hostMode == .quarantine || hostMode == .adopting
                    ? "호스트 점검 중에는 메시지를 보낼 수 없습니다."
                    : (canCompose
                        ? "보관한 대화라 읽기만 할 수 있어요. 이어서 쓰려면 보관을 해제하세요."
                        : "보기 전용으로 연결된 기기에서는 메시지를 보낼 수 없습니다."))
            VStack(spacing: 0) {
                Rectangle().fill(palette.line2).frame(height: 0.5)
                Text(notice)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.vertical, AgentFlowSpace.u3)
                    .accessibilityIdentifier("project-composer-notice")
            }
            .background(palette.s2, ignoresSafeAreaEdges: .bottom)
        } else {
            let session = state.session ?? cachedSession
            let isTurnInFlight = state.isTurnInFlight
                || (state.session == nil && cachedSession?.isActiveTurn == true)
            VStack(spacing: AgentFlowSpace.u1) {
                if let attachedMaterial = state.attachedMaterial {
                    AttachedMaterialBar(
                        material: attachedMaterial,
                        refusal: state.materialSendRefusal,
                        onRefreshMaterial: openMaterialPicker,
                        onSwitchTarget: nil,
                        onUnlink: { store.send(.clearAttachedMaterial) }
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                }
                if !state.attachedQuotes.isEmpty || state.recallSendRefusal != nil {
                    AttachedQuotesBannerView(
                        quotes: state.attachedQuotes,
                        refusal: state.recallSendRefusal,
                        isVerifying: isVerifyingQuotes,
                        onRemoveQuote: { sid, iid in
                            store.send(.removeQuote(sessionId: sid, itemId: iid))
                        },
                        onDismissRefusal: {
                            store.send(.dismissRecallRefusal)
                        }
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                }
                let canOpenRecallSearch = projectsStore != nil
                    && connectionStore != nil
                    && (recallClient != nil || connectionStore?.state.workspace != nil)
                UnifiedChatComposer(
                    text: Binding(
                        get: { state.composerText },
                        set: { store.send(.updateComposer($0)) }
                    ),
                    voiceContext: [sessionId, state.sessionId, projectId, hostId],
                    placeholder: assignedTask == nil ? "메시지 또는 작업을 입력하세요…" : "이 작업에 할 말을 입력하세요…",
                    compactPlaceholder: "메시지 입력",
                    isSending: state.isSending || isVerifyingQuotes,
                    canSend: canSend && !isVerifyingQuotes,
                    isRunning: isTurnInFlight,
                    isStopping: state.isInterrupting,
                    onStop: (canCompose && !state.isInterrupting) ? { store.send(.interruptSession) } : nil,
                    isFocused: $composerFocused,
                    directoryTarget: .session(sessionId),
                    quickActions: ComposerMaterialAccess.quickActions(for: materialAccess, canCompose: canCompose),
                    onQuickAction: { _ in openMaterialPicker?() },
                    onRecallQuote: canOpenRecallSearch ? { showRecallSearch = true } : nil,
                    attachments: Binding(
                        get: { store.state.attachments },
                        set: { store.send(.updateAttachments($0)) }
                    ),
                    onAttachmentError: { store.send(.reportAttachmentError($0)) },
                    modelConfig: modelRepository.map { repo in
                        UnifiedComposerModelConfig(
                            repository: repo,
                            target: .session(sessionId),
                            currentProvider: session?.provider,
                            currentModel: session?.model,
                            selection: Binding(
                                get: { store.state.selectedModel },
                                set: { store.send(.selectModel($0)) }
                            ),
                            isDisabled: state.isSending || isVerifyingQuotes
                        )
                    },
                    textFieldIdentifier: "project-composer-field",
                    sendButtonIdentifier: "project-composer-send",
                    onSubmit: {
                        guard canSend, !isVerifyingQuotes else { return }
                        composerFocused = false
                        if state.attachedQuotes.isEmpty {
                            store.send(.sendMessage)
                            return
                        }
                        let activeClient = recallClient ?? connectionStore?.state.workspace?.conversationRecallClient()
                        let resolvedProjectId = sessionProjectId
                        let isConnected = (hostId != nil) && (connectionStore?.state.requiresRepair != true)
                        let requiresRepair = connectionStore?.state.requiresRepair ?? false
                        let quotesToVerify = state.attachedQuotes
                        let startSessionId = state.sessionId
                        let startHostId = hostId
                        let startPairedGeneration = connectionStore?.state.pairedGeneration
                        isVerifyingQuotes = true
                        Task {
                            defer { isVerifyingQuotes = false }
                            let verification = await NewSessionRecallController.verifySessionQuotesBeforeSend(
                                quotes: quotesToVerify,
                                targetProjectId: resolvedProjectId,
                                hostId: startHostId,
                                isConnected: isConnected,
                                requiresRepair: requiresRepair,
                                scope: sessionScope,
                                client: activeClient,
                                onUnauthorized: { connectionStore?.send(.sessionUnauthorized) }
                            )
                            let currentHostId = connectionStore?.state.activeProfile?.id ?? hostId
                            guard store.state.sessionId == startSessionId,
                                  hostId == startHostId,
                                  currentHostId == startHostId,
                                  connectionStore?.state.pairedGeneration == startPairedGeneration else {
                                return
                            }
                            switch verification {
                            case .success(let verifiedRefs):
                                store.send(.sendMessageWithVerifiedQuotes(verifiedRefs))
                            case .failure(let reason):
                                store.send(.reportRecallSendBlocked(reason))
                            }
                        }
                    }
                )
                .composerMaterialPicker(
                    isPresented: $choosingMaterial,
                    access: materialAccess,
                    projectId: sessionProjectId
                )
            }
        }
    }
}

public struct SessionProgressObservationCard: View {
    @Environment(\.colorScheme) private var colorScheme
    private let reportedTodoLists: [SessionReportedTodoList]
    private let observedSubagents: [SessionObservedSubagent]
    private let subagentStopPhases: [String: SubagentStopPhase]
    private let canStopSubagent: (SessionObservedSubagent) -> Bool
    private let onStopSubagent: ((SessionObservedSubagent) -> Void)?

    public init(
        reportedTodoLists: [SessionReportedTodoList],
        observedSubagents: [SessionObservedSubagent],
        subagentStopPhases: [String: SubagentStopPhase] = [:],
        canStopSubagent: @escaping (SessionObservedSubagent) -> Bool = { _ in false },
        onStopSubagent: ((SessionObservedSubagent) -> Void)? = nil
    ) {
        self.reportedTodoLists = reportedTodoLists
        self.observedSubagents = observedSubagents
        self.subagentStopPhases = subagentStopPhases
        self.canStopSubagent = canStopSubagent
        self.onStopSubagent = onStopSubagent
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2_5) {
            if !reportedTodoLists.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Text("보고된 진행 체크리스트")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        if let latest = reportedTodoLists.last {
                            StatusPill(
                                text: "완료 \(latest.completedCount)/\(latest.totalCount)",
                                tone: latest.completedCount == latest.totalCount && latest.totalCount > 0 ? .done : .running
                            )
                            .accessibilityIdentifier("session-reported-todo-progress")
                        }
                    }
                    Text("에이전트가 보고한 계획 목록이며 실제 하위 작업 진행이나 서버의 완료 판정과는 별개입니다.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                    if let latest = reportedTodoLists.last {
                        ForEach(latest.todos) { todo in
                            HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                                StatusPill(text: todo.status.labelKo, tone: todo.status.tone)
                                Text(todo.text)
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            .accessibilityIdentifier("session-reported-todo-\(todo.id)")
                        }
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
                .accessibilityIdentifier("session-reported-todo-section")
            }

            if !observedSubagents.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Text("제공자 관찰 하위 에이전트")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        KindTag("\(observedSubagents.count)개 관찰")
                    }
                    Text("제공자 스트림에서 실제로 관찰된 하위 작업의 시작·종료·연결 단절 수명입니다.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                    ForEach(observedSubagents) { child in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                                StatusPill(text: child.status.labelKo, tone: child.status.tone)
                                if let agentType = child.agentType, !agentType.isEmpty {
                                    KindTag(agentType)
                                }
                                KindTag(child.childThreadId)
                            }
                            if let desc = child.description, !desc.isEmpty {
                                Text(desc)
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            if let summary = child.summary, !summary.isEmpty {
                                Text(summary)
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg2)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            if let stats = child.stats {
                                let parts = [
                                    stats.totalTokens.map { "\($0.formatted()) 토큰" },
                                    stats.toolUses.map { "도구 \($0)회" },
                                    stats.durationMs.map { "\($0)ms" }
                                ].compactMap { $0 }
                                if !parts.isEmpty {
                                    Text(parts.joined(separator: " · "))
                                        .font(AgentFlowFont.monoXxs)
                                        .foregroundStyle(palette.fg3)
                                }
                            }
                            let stopPhase = subagentStopPhases[child.id]
                            if let onStopSubagent, canStopSubagent(child) {
                                Button("이 작업 멈추기") {
                                    onStopSubagent(child)
                                }
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                                .accessibilityIdentifier("session-subagent-stop-\(child.childThreadId)")
                            } else if case .stopping = stopPhase {
                                HStack(spacing: AgentFlowSpace.u1_5) {
                                    ProgressView()
                                        .controlSize(.small)
                                    Text("멈춤 요청 중…")
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg2)
                                }
                                .accessibilityIdentifier("session-subagent-stopping-\(child.childThreadId)")
                            } else if case .requested = stopPhase {
                                StatusPill(text: "멈춤 요청됨", tone: .needs)
                                    .accessibilityIdentifier("session-subagent-stop-requested-\(child.childThreadId)")
                            } else if case .unknown = stopPhase {
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                    StatusPill(text: "전달 결과 불명", tone: .needs)
                                    Text("자동 재시도하지 않습니다. 최신 상태를 확인해 주세요.")
                                        .font(AgentFlowFont.xxxs)
                                        .foregroundStyle(palette.fg3)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                .accessibilityIdentifier("session-subagent-stop-unknown-\(child.childThreadId)")
                            }
                            if case .notice(let noticeText) = stopPhase {
                                Text(noticeText)
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg2)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .accessibilityIdentifier("session-subagent-stop-notice-\(child.childThreadId)")
                            }
                        }
                        .padding(AgentFlowSpace.u2_5)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(palette.s2)
                        )
                        .accessibilityIdentifier("session-observed-subagent-\(child.childThreadId)")
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
                .accessibilityIdentifier("session-observed-subagents-section")
            }
        }
    }
}

private struct TaskQuestionKey: Equatable {
    let sessionId: String
    let question: SessionUserQuestion?
}
