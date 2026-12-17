import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct BriefingView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    private let board: BoardStore
    private let orchestrator: OrchestratorStore
    private let bots: BotsStore?
    private let hostMode: HostMode?
    private let connection: ConnectionStore
    private let projects: ProjectsStore?
    private let modelRepository: (any ComposerModelRepository)?
    private let appUpdates: AppUpdateStore?
    private let unreadCount: Int
    private let qaPendingCount: Int
    private let estopActive: Bool
    private let onOpenCard: (BoardCard) -> Void
    private let onOpenConfirmations: () -> Void
    private let onOpenProjects: () -> Void
    private let onOpenWork: (String) -> Void
    private let onOpenWorkflow: () -> Void
    private let onOpenConnections: () -> Void
    private let onOpenDiagnostics: () -> Void
    @State private var showingRecent = false
    private enum ProjectAction: Identifiable {
        case work
        case newSession

        var id: Self { self }
    }

    @State private var choosingFor: ProjectAction?
    private let onOpenProjectSession: (String, String, String) -> Void
    private let onOpenQa: () -> Void
    private let onOpenNotifications: () -> Void
    private let onOpenHalt: () -> Void
    private let onOpenSettings: () -> Void
    private let onNewSession: (ProjectSummary) -> Void
    private let onOpenBots: () -> Void
    private let onOpenSchedules: () -> Void
    private let onOpenUsage: () -> Void
    private let onOpenAppUpdates: () -> Void
    private let onPair: () -> Void

    private enum PendingDeviceUpdateAction {
        case openUpdates
        case openPair
        case openSettings
    }

    @FocusState private var composerFocused: Bool
    @AccessibilityFocusState private var targetButtonFocused: Bool
    @State private var quickAccessPresented = false
    @State private var deviceUpdateMenuPresented = false
    @State private var pendingDeviceUpdateAction: PendingDeviceUpdateAction?
    @State private var pendingOpenUpdatesAfterQuickAccess = false
    @State private var choosingTarget = false
    @State private var browsingMaterials = false
    @State private var focusComposerAfterTargetDismiss = false
    @State private var focusComposerAfterDraftSheetDismiss = false
    @State private var searching = false
    @AppStorage("home.showSuggestions") private var suggestions = true
    @State private var pendingQuickAccessAction: HomeQuickAccessAction?
    @State private var attentionExpanded = false

    public init(
        board: BoardStore,
        orchestrator: OrchestratorStore,
        bots: BotsStore? = nil,
        hostMode: HostMode? = nil,
        connection: ConnectionStore,
        projects: ProjectsStore? = nil,
        modelRepository: (any ComposerModelRepository)? = nil,
        appUpdates: AppUpdateStore? = nil,
        unreadCount: Int = 0,
        qaPendingCount: Int = 0,
        estopActive: Bool = false,
        onOpenCard: @escaping (BoardCard) -> Void = { _ in },
        onOpenConfirmations: @escaping () -> Void = {},
        onOpenProjects: @escaping () -> Void = {},
        onOpenWork: @escaping (String) -> Void = { _ in },
        onOpenWorkflow: @escaping () -> Void = {},
        onOpenConnections: @escaping () -> Void = {},
        onOpenDiagnostics: @escaping () -> Void = {},
        onOpenProjectSession: @escaping (String, String, String) -> Void = { _, _, _ in },
        onOpenQa: @escaping () -> Void = {},
        onOpenNotifications: @escaping () -> Void = {},
        onOpenHalt: @escaping () -> Void = {},
        onOpenSettings: @escaping () -> Void = {},
        onNewSession: @escaping (ProjectSummary) -> Void = { _ in },
        onOpenBots: @escaping () -> Void = {},
        onOpenSchedules: @escaping () -> Void = {},
        onOpenUsage: @escaping () -> Void = {},
        onOpenAppUpdates: @escaping () -> Void = {},
        onPair: @escaping () -> Void = {}
    ) {
        self.board = board
        self.orchestrator = orchestrator
        self.bots = bots
        self.hostMode = hostMode
        self.connection = connection
        self.projects = projects
        self.modelRepository = modelRepository
        self.appUpdates = appUpdates
        self.unreadCount = unreadCount
        self.qaPendingCount = qaPendingCount
        self.estopActive = estopActive
        self.onOpenCard = onOpenCard
        self.onOpenConfirmations = onOpenConfirmations
        self.onOpenProjects = onOpenProjects
        self.onOpenWork = onOpenWork
        self.onOpenWorkflow = onOpenWorkflow
        self.onOpenConnections = onOpenConnections
        self.onOpenDiagnostics = onOpenDiagnostics
        self.onOpenProjectSession = onOpenProjectSession
        self.onOpenQa = onOpenQa
        self.onOpenNotifications = onOpenNotifications
        self.onOpenHalt = onOpenHalt
        self.onOpenSettings = onOpenSettings
        self.onNewSession = onNewSession
        self.onOpenBots = onOpenBots
        self.onOpenSchedules = onOpenSchedules
        self.onOpenUsage = onOpenUsage
        self.onOpenAppUpdates = onOpenAppUpdates
        self.onPair = onPair
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let boardState = board.state
        let state = orchestrator.state
        let isConnected = connection.state.activeProfile != nil
        let topPill = HomeConnectionPillState.resolve(
            isConnected: isConnected,
            pendingConfirmations: boardState.titleCount
        )

        GeometryReader { proxy in
            ScrollView {
                if isConnected && state.isLoading && state.messages.isEmpty {
                    HomeConversationLoadingView()
                        .frame(maxWidth: .infinity, minHeight: max(260, proxy.size.height - AgentFlowSpace.u3))
                } else if state.messages.isEmpty {
                    idleCanvas(
                        width: proxy.size.width,
                        minHeight: max(0, proxy.size.height),
                        boardState: boardState,
                        orchestratorState: state,
                        isConnected: isConnected
                    )
                } else {
                    conversationCanvas(
                        boardState: boardState,
                        orchestratorState: state,
                        isConnected: isConnected
                    )
                    #if os(iOS)
                    .background(ChatBottomAnchor())
                    #endif
                }
            }
            .scrollDismissesKeyboard(.interactively)
            .refreshable {
                board.send(.load)
                if isConnected {
                    orchestrator.send(.load)
                    projects?.send(.load)
                }
            }
        }
        .screenBackground(palette, surface: palette.homeCanvas, regions: .all)
        .safeAreaInset(edge: .top, spacing: 0) {
            HomeTopChrome(
                title: isConnected && projects != nil ? state.selectedProjectName ?? "프로젝트 선택" : "AgentFlow",
                pillState: topPill,
                hasAttentionDot: unreadCount > 0 || qaPendingCount > 0,
                estopActive: estopActive,
                onOpenDrawer: {
                    composerFocused = false
                    quickAccessPresented = true
                },
                onTapPill: { handlePillAction(topPill.action) },
                onChooseProject: isConnected && projects != nil ? {
                    composerFocused = false
                    focusComposerAfterTargetDismiss = false
                    choosingTarget = true
                } : nil,
                projectFocus: $targetButtonFocused,
                targetDisabled: state.isSending
            )
            .background(palette.homeCanvas)
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            VStack(spacing: AgentFlowSpace.u0_5) {
                HomeProjectRequestCardView(
                    state: state.projectRequestState,
                    onConfirmCandidate: { candidate in
                        guard connection.state.canEditWorkspace, !estopActive else { return }
                        orchestrator.send(.confirmProjectCandidate(candidate))
                    },
                    onDismiss: { orchestrator.send(.dismissProjectRequestCard) },
                    onOpenSession: onOpenProjectSession
                )

                if let attachedMaterial = state.attachedMaterial {
                    AttachedMaterialBar(
                        material: attachedMaterial,
                        refusal: state.materialSendRefusal,
                        onRefreshMaterial: projects?.state.serverCapabilities.supportsProjectsMaterials == true ? {
                            browsingMaterials = true
                        } : nil,
                        onSwitchTarget: {
                            composerFocused = false
                            choosingTarget = true
                        },
                        onUnlink: {
                            orchestrator.send(.clearAttachedMaterial)
                        }
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                }

                if state.canUndoStarter {
                    HomeStarterUndoStrip(
                        attachmentCount: state.attachments.count,
                        onUndo: {
                            orchestrator.send(.undoStarterDraft)
                            composerFocused = true
                        }
                    )
                }

                if isConnected, let projects {
                    Button("전체 검색") { searching = true }
                    .keyboardShortcut("k")
                    .frame(width: .zero, height: .zero)
                    .clipped()
                    .opacity(0)
                    .accessibilityHidden(true)
                    .sheet(isPresented: $choosingTarget, onDismiss: {
                        if TargetSheetDismissPolicy.shouldFocusComposer(didSelectTarget: focusComposerAfterTargetDismiss) {
                            focusComposerAfterTargetDismiss = false
                            composerFocused = true
                        } else {
                            targetButtonFocused = true
                        }
                    }) {
                        ProjectChooser(store: projects, connection: connection, selected: state.selectedProjectId, home: true) { project in
                            target(project)
                            focusComposerAfterTargetDismiss = project == nil
                        }
                    }
                    .sheet(item: $choosingFor) { action in
                        ProjectChooser(store: projects, connection: connection, selected: nil, home: false, allowsAll: false) { project in
                            if let project { open(action, for: project) }
                        }
                    }
                    .sheet(isPresented: $showingRecent) {
                        NavigationStack {
                            let recent = projects.state.projects.flatMap { project in
                                project.sessions.filter { !$0.isArchived && $0.projectId == project.id }.map { ($0, project) }
                            }.sorted { ($0.0.updatedAt ?? .distantPast) > ($1.0.updatedAt ?? .distantPast) }
                            List {
                                if recent.isEmpty { Text("최근 대화가 없습니다.") }
                                ForEach(recent, id: \.0.id) { session, project in
                                    Button {
                                        showingRecent = false
                                        onOpenProjectSession(project.id, project.name, session.id)
                                    } label: {
                                        NavRowLabel(title: session.title, subtitle: project.name)
                                    }
                                }
                            }
                            .navigationTitle("최근 대화")
                        }
                    }
                    .sheet(isPresented: $searching) {
                        TranscriptSearch(store: projects, connection: connection) { session, project in
                            searching = false
                            onOpenProjectSession(project.id, project.name, session.id)
                        }
                    }
                }

                let allowsHomeAttachments = HomeComposerStateHelper.allowsHomeAttachments(
                    selectedProjectId: state.selectedProjectId,
                    composerText: state.composerText,
                    attachments: state.attachments
                )

                UnifiedChatComposer(
                    text: Binding(
                        get: { state.composerText },
                        set: { orchestrator.send(.updateComposer($0)) }
                    ),
                    placeholder: HomeComposerStateHelper.placeholder,
                    compactPlaceholder: "메시지 입력",
                    isSending: state.isSending,
                    canSend: canSubmit && !pickedBotUnavailable && HomeComposerStateHelper.canSend(
                        text: state.composerText,
                        attachments: state.attachments,
                        isConnected: isConnected,
                        isSending: state.isSending
                    ),
                    isFocused: $composerFocused,
                    directoryTarget: state.selectedProjectId.map { .project($0) } ?? .home,
                    candidateTitle: UserFacingCopy.botsTitle,
                    candidates: botMentions,
                    quickActions: HomeComposerStateHelper.quickActions(isConnected: isConnected).filter {
                        if $0.destination == .chooseProject { return projects != nil && !state.isSending }
                        if case .fillPrompt = $0.destination { return suggestions }
                        return true
                    } + (isConnected && state.selectedProjectId != nil && !state.isSending
                        && projects?.state.serverCapabilities.supportsProjectsMaterials == true
                        ? [HomeComposerQuickAction(id: "home-project-materials-button", title: "최근 자료", systemImage: "doc.text", destination: .openMaterials)]
                        : []),
                    onQuickAction: handleComposerQuickAction,
                    attachments: allowsHomeAttachments ? Binding(
                        get: { orchestrator.state.attachments },
                        set: { orchestrator.send(.updateAttachments($0)) }
                    ) : nil,
                    onAttachmentError: allowsHomeAttachments ? { orchestrator.send(.reportAttachmentError($0)) } : nil,
                    modelConfig: state.selectedProjectId == nil && parseHomeProjectDirective(state.composerText) == nil ? modelRepository.map { repo in
                        let target: ComposerModelTarget? = state.sessionId.flatMap { id in
                            id.isEmpty ? nil : .session(id)
                        }
                        return UnifiedComposerModelConfig(
                            repository: repo,
                            target: target,
                            currentModel: state.currentModel,
                            selection: Binding(
                                get: { orchestrator.state.selectedModel },
                                set: { orchestrator.send(.selectModel($0)) }
                            ),
                            isDisabled: !isConnected || state.isSending
                        )
                    } : nil,
                    footerLabel: isConnected ? footer : nil,
                    footerStyle: footerStyle,
                    cursorEndRequestToken: state.cursorEndRequestToken,
                    textFieldIdentifier: "home-composer-field",
                    sendButtonIdentifier: "home-composer-send",
                    onSubmit: submitPrompt
                )
            }
            .background(palette.homeCanvas)
            .sheet(isPresented: $browsingMaterials, onDismiss: {
                if let id = orchestrator.state.selectedProjectId,
                   connection.state.activeProfile != nil,
                   projects?.state.serverCapabilities.supportsProjectsMaterials == true,
                   projects?.state.projects.contains(where: { $0.id == id }) == true {
                    projects?.send(.loadMaterials(projectId: id, query: nil))
                }
            }) {
                if let projects,
                   let materialProjectId = state.selectedProjectId ?? state.attachedMaterial?.ref.projectId {
                    let materialProjectName = projects.state.projects.first(where: { $0.id == materialProjectId })?.name
                        ?? state.selectedProjectName
                        ?? materialProjectId
                    ProjectMaterialsBrowserSheet(
                        projectId: materialProjectId,
                        projectName: materialProjectName,
                        projects: projects,
                        canAttachForSend: projects.state.serverCapabilities.supportsMaterialRefGuard
                            && connection.state.canEditWorkspace
                            && !estopActive,
                        onAttachMaterial: { draft in
                            orchestrator.send(.attachMaterial(draft))
                        }
                    )
                }
            }
            .sheet(
                isPresented: Binding(
                    get: { orchestrator.state.pendingStarterConfirmation != nil },
                    set: { presented in
                        if !presented {
                            orchestrator.send(.cancelPendingStarter)
                        }
                    }
                ),
                onDismiss: {
                    if TargetSheetDismissPolicy.shouldFocusComposer(didSelectTarget: focusComposerAfterDraftSheetDismiss) {
                        focusComposerAfterDraftSheetDismiss = false
                        composerFocused = true
                    }
                }
            ) {
                if let confirmation = orchestrator.state.pendingStarterConfirmation {
                    HomeStarterDraftProtectionSheet(
                        confirmation: confirmation,
                        onAppend: {
                            focusComposerAfterDraftSheetDismiss = true
                            orchestrator.send(.applyPendingStarter(.append))
                        },
                        onReplace: {
                            focusComposerAfterDraftSheetDismiss = true
                            orchestrator.send(.applyPendingStarter(.replace))
                        },
                        onCancel: {
                            focusComposerAfterDraftSheetDismiss = false
                            orchestrator.send(.cancelPendingStarter)
                        }
                    )
                }
            }
        }
        .onAppear {
            if let projects { syncTargets(projects.state.projects) }
            if isConnected && (state.sessionId == nil || state.messages.isEmpty) && !state.isFetching {
                orchestrator.send(.load)
            }
            if isConnected, let projects, projects.state.projects.isEmpty && !projects.state.isLoading {
                projects.send(.load)
            }
        }
        .onChange(of: DirectoryScope(connection.state)) { _, _ in
            choosingFor = nil
            pendingQuickAccessAction = nil
            quickAccessPresented = false
            deviceUpdateMenuPresented = false
            pendingDeviceUpdateAction = nil
            choosingTarget = false
            browsingMaterials = false
            focusComposerAfterTargetDismiss = false
            focusComposerAfterDraftSheetDismiss = false
            searching = false
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active && isConnected {
                orchestrator.send(.load)
                projects?.send(.load)
            }
        }
        .onChange(of: projects?.state.projects ?? []) { _, updated in
            syncTargets(updated)
        }
        .task(id: "\(isConnected)-\(scenePhase == .active)-\(state.sessionId ?? "")") {
            guard isConnected, scenePhase == .active, let sessionId = state.sessionId, !sessionId.isEmpty else { return }
            await Self.runSyncLoop(sessionId: sessionId, store: orchestrator)
        }
        .accessibilityHidden(quickAccessPresented)
        .mobileDrawer(isPresented: $quickAccessPresented, onDismiss: executePendingQuickAccess) {
            HomeQuickAccessSheet(
                items: HomeQuickAccessItem.items(
                    unreadCount: unreadCount,
                    qaPendingCount: qaPendingCount,
                    estopActive: estopActive,
                    activeHostLabel: connection.state.activeProfile?.label
                ),
                activeHostLabel: connection.state.activeProfile?.label,
                onSelect: { action in
                    pendingQuickAccessAction = action
                    quickAccessPresented = false
                },
                onClose: {
                    quickAccessPresented = false
                },
                projects: projects?.state.projects ?? [],
                onTarget: state.isSending ? nil : { project in
                    target(project)
                    quickAccessPresented = false
                    composerFocused = false
                },
                installedVersion: appUpdates?.state.installed.version ?? InstalledAppIdentity.current().version,
                availableUpdateVersion: appUpdates?.state.availableSnapshot?.latestVersion,
                onOpenAppUpdates: {
                    pendingOpenUpdatesAfterQuickAccess = true
                    quickAccessPresented = false
                },
                selectedAccount: state.selectedModel?.accountId,
                workspaceAvailable: isConnected && projects != nil
            )
        }
        .sheet(isPresented: $deviceUpdateMenuPresented, onDismiss: executePendingDeviceUpdateAction) {
            DeviceUpdateMenuSheet(
                installed: appUpdates?.state.installed ?? InstalledAppIdentity.current(),
                availableVersion: appUpdates?.state.availableSnapshot?.latestVersion,
                activeHostLabel: connection.state.activeProfile?.label,
                isConnected: isConnected,
                onOpenUpdates: {
                    pendingDeviceUpdateAction = .openUpdates
                    deviceUpdateMenuPresented = false
                },
                onOpenPair: {
                    pendingDeviceUpdateAction = .openPair
                    deviceUpdateMenuPresented = false
                },
                onOpenSettings: {
                    pendingDeviceUpdateAction = .openSettings
                    deviceUpdateMenuPresented = false
                },
                onClose: {
                    pendingDeviceUpdateAction = nil
                    deviceUpdateMenuPresented = false
                }
            )
            .presentationDetents([.medium])
            .presentationDragIndicator(.hidden)
            .presentationCornerRadius(28)
        }
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar)
        #endif
    }

    private func idleCanvas(
        width: CGFloat,
        minHeight: CGFloat,
        boardState: BoardState,
        orchestratorState: OrchestratorState,
        isConnected: Bool
    ) -> some View {
        let idlePill = HomeConnectionPillState.resolveIdleBanner(
            isConnected: isConnected,
            pendingConfirmations: boardState.titleCount
        )

        let compact = minHeight < AgentFlowLayout.homeStarterRegularHeight
        return VStack(spacing: compact ? AgentFlowSpace.u1 : AgentFlowSpace.u3) {
            if isConnected, let projects, let id = orchestratorState.selectedProjectId,
               let project = projects.state.projects.first(where: { $0.id == id }) {
                ProjectStartPanel(
                    projectId: id,
                    projectName: project.name,
                    projects: projects,
                    showSuggestions: suggestions && !orchestratorState.isSending,
                    onBrowseMaterials: {
                        composerFocused = false
                        browsingMaterials = true
                    },
                    onSuggest: applyStarterDraft
                )
            } else {
                Spacer(minLength: compact ? AgentFlowSpace.u1 : AgentFlowSpace.u7)
                HomeStartSection(
                    items: HomeStarterItem.defaultItems,
                    showStarters: suggestions && !orchestratorState.isSending,
                    idlePill: idlePill,
                    onTapPill: handlePillAction,
                    onSelectStarter: handleStarterItem,
                    width: width,
                    compactHeight: compact,
                    onOpenBots: composerFocused ? nil : onOpenBots
                )
            }

            if let appUpdates,
               appUpdates.state.showsHomeNotice,
               let latestVersion = appUpdates.state.availableSnapshot?.latestVersion {
                AppUpdateNoticeBanner(version: latestVersion) {
                    composerFocused = false
                    onOpenAppUpdates()
                }
            }

            if let error = orchestratorState.errorMessage {
                RefusalNoticeBanner(title: "지시를 보내지 못했습니다", detail: error)
            }

            Spacer(minLength: AgentFlowSpace.u2)

            if isConnected,
               let latest = HomeRecentSessionResolver.latestNonArchived(
                   in: projects?.state.projects ?? [],
                   selectedProjectId: orchestratorState.selectedProjectId
               ) {
                HomeRecentConversationCard(
                    project: latest.project,
                    session: latest.session,
                    onOpen: {
                        onOpenProjectSession(latest.project.id, latest.project.name, latest.session.id)
                    }
                )
            }

            if isConnected && !boardState.attentionCards.isEmpty {
                HomeAttentionCardsSection(
                    cards: boardState.attentionCards,
                    totalAttentionCount: boardState.titleCount,
                    estopActive: estopActive,
                    isExpanded: $attentionExpanded,
                    onOpenCard: onOpenCard,
                    onOpenConfirmations: onOpenConfirmations
                )
            }
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.bottom, AgentFlowSpace.u2)
        .frame(maxWidth: .infinity, minHeight: minHeight)
    }

    private func conversationCanvas(
        boardState: BoardState,
        orchestratorState: OrchestratorState,
        isConnected: Bool
    ) -> some View {
        let lastAssistantOffset = orchestratorState.messages.lastIndex { $0.role == .orchestrator }
        let choiceBlocked = !canSubmit || orchestratorState.isSending || orchestratorState.showsThinkingIndicator

        return VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
            if let appUpdates,
               appUpdates.state.showsHomeNotice,
               let latestVersion = appUpdates.state.availableSnapshot?.latestVersion {
                AppUpdateNoticeBanner(version: latestVersion) {
                    composerFocused = false
                    onOpenAppUpdates()
                }
            }
            if isConnected && !boardState.attentionCards.isEmpty {
                HomeAttentionCardsSection(
                    cards: boardState.attentionCards,
                    totalAttentionCount: boardState.titleCount,
                    estopActive: estopActive,
                    isExpanded: $attentionExpanded,
                    onOpenCard: onOpenCard,
                    onOpenConfirmations: onOpenConfirmations
                )
            }

            ForEach(Array(orchestratorState.messages.enumerated()), id: \.element.id) { offset, message in
                let isLatestAssistant = offset == lastAssistantOffset
                    && !orchestratorState.messages[(offset + 1)...].contains { $0.role == .user }
                Group {
                    if message.isError {
                        RefusalNoticeBanner(title: "실행 오류", detail: message.text)
                    } else if message.role == .user {
                        HomeUserBubble(text: message.text)
                    } else {
                        HomeAssistantProse(
                            text: message.text,
                            genuiBlocksJson: message.genuiBlocksJson,
                            canChoose: isLatestAssistant && !choiceBlocked,
                            submittedBlockIds: orchestratorState.submittedChoiceBlockIds,
                            isSendingChoice: orchestratorState.isSending && orchestratorState.activeSendIsChoice,
                            onSelectChoice: { block, optionId in
                                guard let option = block.options.first(where: { $0.id == optionId }) else { return }
                                orchestrator.send(.submitChoice(option.title, blockId: block.id))
                            }
                        )
                    }
                }
                .id(message.id)
            }

            if orchestratorState.showsThinkingIndicator {
                HomeAssistantThinkingRow()
                    .id("home-thinking-row")
            }

            if let error = orchestratorState.errorMessage {
                RefusalNoticeBanner(title: "지시를 보내지 못했습니다", detail: error)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.top, AgentFlowSpace.u2)
        .padding(.bottom, AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var needsTarget: Bool {
        orchestrator.state.needsTargetReselection
    }

    private var footer: String? {
        if needsTarget { return "선택한 프로젝트가 없습니다. 받는 곳을 다시 선택하세요." }
        if estopActive { return "긴급 중지 중입니다." }
        if !connection.state.canEditWorkspace { return "연결 상태와 쓰기 권한을 확인하세요." }
        if pickedBotUnavailable {
            return bots?.state.isLoading == true ? "봇 목록을 확인하고 있어요." : "선택한 봇을 확인할 수 없어요. @로 다시 선택하세요."
        }
        if let name = orchestrator.state.selectedProjectName ?? parseHomeProjectDirective(orchestrator.state.composerText)?.projectName {
            if let device = connection.state.activeProfile?.label, !device.isEmpty {
                return "\(device) · \(name)"
            }
            return name
        }
        return nil
    }

    private var footerStyle: ComposerFooterStyle {
        HomeComposerStateHelper.footerStyle(
            selectedProjectName: orchestrator.state.selectedProjectName,
            hasDirective: parseHomeProjectDirective(orchestrator.state.composerText) != nil,
            needsTarget: needsTarget,
            estopActive: estopActive,
            canEditWorkspace: connection.state.canEditWorkspace
        )
    }

    private var botMentions: [ComposerCandidate] {
        guard composerFocused, let bots, !MobileBotActionGate.isHostBlocked(hostMode) else { return [] }
        let text = orchestrator.state.composerText
        let profile = connection.state.activeProfile
        let matches = HomeComposerStateHelper.botMentions(orchestrator.state, roster: bots.state, canSubmit: canSubmit)
        return matches.map { candidate in
            ComposerCandidate(
                id: "home-mention-\(candidate.botId)",
                prefix: "@",
                title: candidate.displayName,
                detail: "@\(candidate.slug)"
            ) {
                guard profile == connection.state.activeProfile, text == orchestrator.state.composerText,
                      HomeComposerStateHelper.botMentions(
                        orchestrator.state, roster: bots.state, canSubmit: canSubmit
                      ).contains(candidate) else { return }
                let draft = HomeComposerStateHelper.mentionDraft(candidate, in: text)
                orchestrator.send(.updateComposer(draft, pickedBot: candidate))
                composerFocused = true
            }
        }
    }

    private var pickedBotUnavailable: Bool {
        HomeComposerStateHelper.pickedBotUnavailable(orchestrator.state, roster: bots?.state, hostMode: hostMode)
    }

    private var canSubmit: Bool {
        guard connection.state.canEditWorkspace, !estopActive, !needsTarget else { return false }
        guard let id = orchestrator.state.selectedProjectId else { return true }
        return projects?.state.projects.contains(where: { $0.id == id }) == true
    }

    private func target(_ project: ProjectSummary?) {
        guard !orchestrator.state.isSending else { return }
        if let project, projects?.state.projects.contains(where: { $0.id == project.id }) != true { return }
        orchestrator.send(.selectProjectTarget(id: project?.id, name: project?.name))
    }

    private func syncTargets(_ updated: [ProjectSummary]) {
        orchestrator.send(.syncAvailableProjects(updated))
    }

    private func submitPrompt() {
        guard canSubmit, !pickedBotUnavailable, HomeComposerStateHelper.canSend(
            text: orchestrator.state.composerText,
            attachments: orchestrator.state.attachments,
            isConnected: connection.state.activeProfile != nil,
            isSending: orchestrator.state.isSending
        ) else {
            return
        }
        composerFocused = false
        orchestrator.send(.submitPrompt)
    }

    private func handleStarterItem(_ item: HomeStarterItem) {
        switch item.action {
        case .fillPrompt(let prompt):
            applyStarterDraft(prompt)
        case .openProjectPicker:
            composerFocused = false
            if connection.state.activeProfile != nil, projects != nil {
                focusComposerAfterTargetDismiss = false
                choosingTarget = true
            } else if connection.state.activeProfile == nil {
                onPair()
            } else {
                onOpenProjects()
            }
        }
    }

    private func applyStarterDraft(_ prompt: String) {
        guard !orchestrator.state.isSending else { return }
        orchestrator.send(.requestStarterPrompt(prompt))
        if orchestrator.state.pendingStarterConfirmation == nil {
            composerFocused = true
        } else {
            composerFocused = false
        }
    }

    private func handleComposerQuickAction(_ destination: HomeComposerQuickAction.Destination) {
        switch destination {
        case .openBots:
            composerFocused = false
            onOpenBots()
        case .chooseProject:
            guard projects != nil, connection.state.activeProfile != nil, !orchestrator.state.isSending else { return }
            composerFocused = false
            focusComposerAfterTargetDismiss = false
            choosingTarget = true
        case .openMaterials:
            guard connection.state.activeProfile != nil, !orchestrator.state.isSending,
                  orchestrator.state.selectedProjectId != nil,
                  projects?.state.serverCapabilities.supportsProjectsMaterials == true else { return }
            browsingMaterials = true
        case .fillPrompt(let prompt):
            applyStarterDraft(prompt)
        case .openConfirmations:
            composerFocused = false
            onOpenConfirmations()
        case .openProjects:
            composerFocused = false
            onOpenProjects()
        case .openPair:
            composerFocused = false
            onPair()
        }
    }

    private func handlePillAction(_ action: HomeConnectionPillAction) {
        composerFocused = false
        switch action {
        case .pair:
            onPair()
        case .openConfirmations:
            onOpenConfirmations()
        case .openSettings:
            deviceUpdateMenuPresented = true
        }
    }

    private func executePendingDeviceUpdateAction() {
        guard let action = pendingDeviceUpdateAction else { return }
        pendingDeviceUpdateAction = nil
        switch action {
        case .openUpdates:
            onOpenAppUpdates()
        case .openPair:
            onPair()
        case .openSettings:
            onOpenSettings()
        }
    }

    private func open(_ action: ProjectAction, for project: ProjectSummary) {
        switch action {
        case .work: onOpenWork(project.id)
        case .newSession: onNewSession(project)
        }
    }

    private func executePendingQuickAccess() {
        if pendingOpenUpdatesAfterQuickAccess {
            pendingOpenUpdatesAfterQuickAccess = false
            onOpenAppUpdates()
            return
        }
        guard let action = pendingQuickAccessAction else { return }
        pendingQuickAccessAction = nil
        switch action {
        case .recent:
            if connection.state.activeProfile == nil { onPair() }
            else if projects != nil { showingRecent = true }
            else { onOpenProjects() }
        case .workflow:
            onOpenWorkflow()
        case .connections:
            onOpenConnections()
        case .diagnostics:
            onOpenDiagnostics()
        case .changes, .compose, .newTask:
            guard connection.state.activeProfile != nil else { onPair(); return }
            guard let projects else { onOpenProjects(); return }
            let intent: ProjectAction = action == .changes ? .work : .newSession
            if let project = projects.state.projects.first(where: { $0.id == orchestrator.state.selectedProjectId }) {
                open(intent, for: project)
            } else {
                choosingFor = intent
            }
        case .search:
            searching = true
        case .bots:
            onOpenBots()
        case .approvals:
            onOpenConfirmations()
        case .schedules:
            onOpenSchedules()
        case .usage:
            onOpenUsage()
        case .projects:
            onOpenProjects()
        case .qa:
            onOpenQa()
        case .notifications:
            onOpenNotifications()
        case .halt:
            onOpenHalt()
        case .settings:
            onOpenSettings()
        case .pair:
            onPair()
        }
    }

    @MainActor
    public static func runSyncLoop(
        sessionId: String,
        store: OrchestratorStore,
        policy: ProjectSessionPollPolicy = .default,
        sleep: @escaping @Sendable (TimeInterval) async throws -> Void = { seconds in
            try await Task.sleep(for: .seconds(seconds))
        }
    ) async {
        var activePolls = 0
        while !Task.isCancelled {
            let step = policy.nextStep(
                isActiveTurn: store.state.showsThinkingIndicator,
                activePolls: activePolls
            )
            activePolls = step.nextActivePolls
            do {
                try await sleep(step.delaySeconds)
            } catch {
                break
            }
            if Task.isCancelled { break }
            guard store.state.sessionId == sessionId else { break }
            if !store.state.isFetching {
                store.send(.refresh)
            }
        }
    }
}

private struct HomeProjectRequestCardView: View {
    @Environment(\.colorScheme) private var colorScheme
    let state: HomeProjectRequestUiState
    let onConfirmCandidate: (HomeProjectCandidate) -> Void
    let onDismiss: () -> Void
    let onOpenSession: (String, String, String) -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let cardShape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)

        switch state {
        case .idle:
            EmptyView()
        case .sending(let targetLabel, let content):
            HStack(spacing: AgentFlowSpace.u2) {
                ProgressView()
                    .controlSize(.small)
                    .tint(palette.running)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text("\(targetLabel) PM에게 요청 전달 중")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text(content)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u2)
            .background(cardShape.fill(palette.s1))
            .overlay(cardShape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            .padding(.horizontal, AgentFlowSpace.u4)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("home-project-request-sending")
        case .ambiguous(_, let reason, let content, let candidates, let confirmingProjectId, let error):
            let busy = confirmingProjectId != nil
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            StatusPill(text: "프로젝트 선택 필요", tone: .needs)
                            Text(content)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                                .lineLimit(1)
                        }
                        Text(homeProjectAmbiguityMessage(reason))
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg)
                    }
                    Spacer(minLength: 0)
                    let dismissIcon = Image(systemName: "xmark")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                    if busy {
                        dismissIcon
                            .opacity(0.55)
                            .accessibilityElement(children: .combine)
                            .accessibilityLabel("선택 취소")
                    } else {
                        Button {
                            guard !busy else { return }
                            onDismiss()
                        } label: {
                            dismissIcon
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("선택 취소")
                    }
                }

                if candidates.isEmpty {
                    Text("선택할 수 있는 활성 프로젝트가 없어요. 먼저 프로젝트를 추가해 주세요.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                } else {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            ForEach(candidates) { candidate in
                                let isSelected = confirmingProjectId == candidate.projectId
                                let chipLabel = HStack(spacing: AgentFlowSpace.u1) {
                                    if isSelected {
                                        ProgressView().controlSize(.mini)
                                    }
                                    Text(candidate.projectName)
                                        .font(AgentFlowFont.ui.weight(.medium))
                                        .foregroundStyle(busy && !isSelected ? palette.fg3 : palette.fg)
                                }
                                .padding(.horizontal, AgentFlowSpace.u3)
                                .padding(.vertical, AgentFlowSpace.u2)
                                .background(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .fill(palette.s2)
                                )
                                .overlay(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline)
                                )
                                .frame(minWidth: 44, minHeight: 44)
                                .contentShape(Rectangle())

                                if busy {
                                    chipLabel
                                        .opacity(isSelected ? 1.0 : 0.55)
                                        .accessibilityElement(children: .combine)
                                        .accessibilityLabel(candidate.projectName)
                                        .accessibilityIdentifier("home-project-candidate-\(candidate.projectId)")
                                } else {
                                    Button {
                                        guard !busy else { return }
                                        onConfirmCandidate(candidate)
                                    } label: {
                                        chipLabel
                                    }
                                    .buttonStyle(.plain)
                                    .accessibilityIdentifier("home-project-candidate-\(candidate.projectId)")
                                }
                            }
                        }
                    }
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("home-project-ambiguity-candidates")
                }

                if let error, !error.isEmpty {
                    Text(error)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.failed)
                        .accessibilityIdentifier("home-project-ambiguity-error")
                }
            }
            .padding(AgentFlowSpace.u3)
            .background(cardShape.fill(palette.s1))
            .overlay(cardShape.strokeBorder(palette.needs.opacity(0.42), lineWidth: AgentFlowBorder.hairline))
            .padding(.horizontal, AgentFlowSpace.u4)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("home-project-ambiguity-card")
        case .delivered(_, let projectId, let projectName, let sessionId, let content):
            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: "checkmark.circle.fill")
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.done)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text("\(projectName) PM에게 요청을 전달했어요")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text(content)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
                Button {
                    onOpenSession(projectId, projectName, sessionId)
                } label: {
                    Text("PM 대화 보기")
                        .font(AgentFlowFont.xxs.weight(.medium))
                        .foregroundStyle(palette.fg2)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("home-project-open-session")
                Button {
                    onDismiss()
                } label: {
                    Image(systemName: "xmark")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("결과 닫기")
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u2)
            .background(cardShape.fill(palette.s1))
            .overlay(cardShape.strokeBorder(palette.done.opacity(0.38), lineWidth: AgentFlowBorder.hairline))
            .padding(.horizontal, AgentFlowSpace.u4)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("home-project-request-delivered")
        case .error(let targetLabel, _, let message):
            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: "exclamationmark.circle.fill")
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.failed)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text("\(targetLabel) 요청을 전달하지 못했어요")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.failed)
                    Text(message)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                Spacer(minLength: 0)
                Button {
                    onDismiss()
                } label: {
                    Image(systemName: "xmark")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("오류 닫기")
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u2)
            .background(cardShape.fill(palette.s1))
            .overlay(cardShape.strokeBorder(palette.failed.opacity(0.40), lineWidth: AgentFlowBorder.hairline))
            .padding(.horizontal, AgentFlowSpace.u4)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("home-project-request-error")
        }
    }
}
