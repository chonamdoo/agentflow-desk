import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct BriefingView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.isHostReachableOnline) private var isHostReachableOnline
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
    private let hasShellConnectionBanner: Bool
    private let onOpenCard: (BoardCard) -> Void
    private let onOpenConfirmations: () -> Void
    private let onOpenProjects: () -> Void
    private let onOpenWork: (String) -> Void
    private let onOpenWorkflow: () -> Void
    private let onOpenConnections: () -> Void
    private let onOpenDiagnostics: () -> Void
    private let onOpenProjectSession: (String, String, String) -> Void
    private let onOpenQa: () -> Void
    private let onOpenNotifications: () -> Void
    private let onOpenHalt: () -> Void
    private let onOpenSettings: () -> Void
    private let onOpenDeviceSettings: () -> Void
    private let onNewSession: (ProjectSummary) -> Void
    private let onOpenBots: () -> Void
    private let onOpenSchedules: () -> Void
    private let onOpenUsage: () -> Void
    private let onOpenAppUpdates: () -> Void
    private let onPair: () -> Void
    private let onOpenBot: ((BotSummary) -> Void)?
    private let onCreateBot: (() -> Void)?
    private let onCreateGroup: (() -> Void)?

    private enum PendingDeviceUpdateAction {
        case openUpdates
        case openPair
        case openSettings
        case openConnections
    }

    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    @Environment(\.scrollToEndTrackerOverride) private var scrollToEndOverride
    @FocusState private var composerFocused: Bool
    @State private var scrollToEnd = ScrollToEndTracker()
    @AccessibilityFocusState private var targetButtonFocused: Bool
    @State private var quickAccessPresented = false
    @State private var deviceUpdateMenuPresented = false
    @State private var pendingDeviceUpdateAction: PendingDeviceUpdateAction?
    @State private var choosingTarget = false
    @State private var browsingMaterials = false
    @State private var focusComposerAfterTargetDismiss = false
    @State private var focusComposerAfterDraftSheetDismiss = false
    @State private var searching = false
    @AppStorage("home.showSuggestions") private var suggestions = true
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
        hasShellConnectionBanner: Bool = false,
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
        onOpenDeviceSettings: (() -> Void)? = nil,
        onNewSession: @escaping (ProjectSummary) -> Void = { _ in },
        onOpenBots: @escaping () -> Void = {},
        onOpenSchedules: @escaping () -> Void = {},
        onOpenUsage: @escaping () -> Void = {},
        onOpenAppUpdates: @escaping () -> Void = {},
        onPair: @escaping () -> Void = {},
        onOpenBot: ((BotSummary) -> Void)? = nil,
        onCreateBot: (() -> Void)? = nil,
        onCreateGroup: (() -> Void)? = nil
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
        self.hasShellConnectionBanner = hasShellConnectionBanner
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
        self.onOpenDeviceSettings = onOpenDeviceSettings ?? onOpenSettings
        self.onNewSession = onNewSession
        self.onOpenBots = onOpenBots
        self.onOpenSchedules = onOpenSchedules
        self.onOpenUsage = onOpenUsage
        self.onOpenAppUpdates = onOpenAppUpdates
        self.onPair = onPair
        self.onOpenBot = onOpenBot
        self.onCreateBot = onCreateBot
        self.onCreateGroup = onCreateGroup
    }

    private func openHomeSheet(_ id: String) -> Bool {
        guard let coordinator = sheetCoordinator else { return false }
        return coordinator.presentSheet(id: id)
    }

    private func closeHomeSheet(_ id: String) {
        sheetCoordinator?.dismissSheet(id: id)
    }

    static func canOpenProjectChooser(
        isConnected: Bool,
        hasProjectsStore: Bool,
        hasSelectableProjects: Bool,
        hasSelectedProject: Bool,
        isHostReachableOnline: Bool
    ) -> Bool {
        isConnected && hasProjectsStore && (isHostReachableOnline || hasSelectableProjects || hasSelectedProject)
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let boardState = board.state
        let state = orchestrator.state
        let isConnected = connection.state.activeProfile != nil
        let isUnreachable = isConnected
            && !connection.state.requiresRepair
            && (!isHostReachableOnline || connection.state.isHealthOffline)
        let topPill = HomeConnectionPillState.resolve(
            isConnected: isConnected,
            pendingConfirmations: boardState.titleCount,
            requiresRepair: connection.state.requiresRepair,
            isUnreachable: isUnreachable
        )

        let activeScrollToEnd = scrollToEndOverride ?? scrollToEnd

        GeometryReader { proxy in
            ScrollView {
                if isConnected && state.isLoading && state.messages.isEmpty {
                    ConversationLoadingSkeleton()
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.top, AgentFlowSpace.u4)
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
                        isConnected: isConnected,
                        isUnreachable: isUnreachable
                    )
                    #if os(iOS)
                    .background(ChatBottomAnchor(tracker: activeScrollToEnd))
                    #endif
                }
            }
            .scrollToEndPill(activeScrollToEnd, isEnabled: !state.messages.isEmpty)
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
                title: isConnected && projects != nil ? HomeStartCopy.recipientTitle(state) : "새 대화",
                pillState: topPill,
                hasAttentionDot: unreadCount > 0 || qaPendingCount > 0,
                estopActive: estopActive,
                onOpenDrawer: {
                    composerFocused = false
                    quickAccessPresented = true
                },
                onTapPill: { handlePillAction(topPill.action) },
                onChooseProject: Self.canOpenProjectChooser(
                    isConnected: isConnected,
                    hasProjectsStore: projects != nil,
                    hasSelectableProjects: !(projects?.state.projects.isEmpty ?? true),
                    hasSelectedProject: state.selectedProjectId != nil,
                    isHostReachableOnline: isHostReachableOnline
                ) ? {
                    composerFocused = false
                    focusComposerAfterTargetDismiss = false
                    if openHomeSheet("home-choose-target") { choosingTarget = true }
                } : nil,
                projectFocus: $targetButtonFocused,
                targetDisabled: state.isSending,
                suppressConnectionStatusButton: hasShellConnectionBanner
            )
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            VStack(spacing: AgentFlowSpace.u0_5) {
                HomeProjectRequestCardView(
                    state: state.projectRequestState,
                    onConfirmCandidate: { candidate in
                        guard connection.state.canEditWorkspaceOnline(isHostReachableOnline: isHostReachableOnline), !estopActive else { return }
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
                            if openHomeSheet("home-materials") { browsingMaterials = true }
                        } : nil,
                        onSwitchTarget: {
                            composerFocused = false
                            if openHomeSheet("home-choose-target") { choosingTarget = true }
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
                    Button("전체 검색") {
                        if openHomeSheet("drawer-search") {
                            searching = true
                        }
                    }
                    .keyboardShortcut("k")
                    .frame(width: .zero, height: .zero)
                    .clipped()
                    .opacity(0)
                    .accessibilityHidden(true)
                    .sheet(isPresented: $choosingTarget, onDismiss: {
                        closeHomeSheet("home-choose-target")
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
                        .environment(\.isHostReachableOnline, isHostReachableOnline)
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
                    voiceContext: [state.sessionId, state.selectedProjectId, state.pickedHomeBot?.botId, connection.state.activeProfile?.id],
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
                    directoryProvider: state.selectedProjectId.flatMap { id in
                        projects?.state.projects.first { $0.id == id }?.defaultProvider
                    },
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
                            currentProvider: state.currentProvider,
                            currentAccountId: state.currentAccountId,
                            currentHostLoginInUse: state.currentHostLoginInUse && state.currentAccountId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty != false,
                            currentModel: state.currentModel,
                            autonomy: state.currentAutonomy,
                            selection: Binding(
                                get: { orchestrator.state.selectedModel },
                                set: { orchestrator.send(.selectModel($0)) }
                            ),
                            isDisabled: !isConnected || state.isSending
                        )
                    } : nil,
                    projectModel: isConnected ? projects?.state.projects.first { $0.id == state.selectedProjectId }?.defaultModel : nil,
                    footerLabel: isConnected ? footer : nil,
                    footerStyle: footerStyle,
                    cursorEndRequestToken: state.cursorEndRequestToken,
                    textFieldIdentifier: "home-composer-field",
                    sendButtonIdentifier: "home-composer-send",
                    onSubmit: submitPrompt
                )
            }
            .background(palette.homeCanvas)
            .overlay(alignment: .top) {
                LinearGradient(
                    colors: [palette.homeCanvas.opacity(0), palette.homeCanvas],
                    startPoint: .top,
                    endPoint: .bottom
                )
                .frame(height: AgentFlowSpace.u4)
                .offset(y: -AgentFlowSpace.u4)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
            #if os(iOS)
            .fullScreenCover(isPresented: $browsingMaterials, onDismiss: {
                closeHomeSheet("home-materials")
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
            #else
            .sheet(isPresented: $browsingMaterials, onDismiss: {
                closeHomeSheet("home-materials")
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
            #endif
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
        .onChange(of: HostDraftScope(connection.state)) { _, _ in
            quickAccessPresented = false
            if deviceUpdateMenuPresented { closeHomeSheet("home-device-menu") }
            deviceUpdateMenuPresented = false
            pendingDeviceUpdateAction = nil
            if choosingTarget { closeHomeSheet("home-choose-target") }
            choosingTarget = false
            if browsingMaterials { closeHomeSheet("home-materials") }
            browsingMaterials = false
            focusComposerAfterTargetDismiss = false
            focusComposerAfterDraftSheetDismiss = false
            if searching {
                closeHomeSheet("drawer-search")
            }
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
        .modifier(WorkspaceDrawer(
            quickAccessPresented: $quickAccessPresented,
            searching: $searching,
            onTarget: { project in
                target(project)
                composerFocused = false
            },
            orchestrator: orchestrator,
            connection: connection,
            projects: projects,
            appUpdates: appUpdates,
            unreadCount: unreadCount,
            qaPendingCount: qaPendingCount,
            estopActive: estopActive,
            onOpenConfirmations: onOpenConfirmations,
            onOpenProjects: onOpenProjects,
            onOpenWork: onOpenWork,
            onOpenWorkflow: onOpenWorkflow,
            onOpenConnections: onOpenConnections,
            onOpenDiagnostics: onOpenDiagnostics,
            onOpenProjectSession: onOpenProjectSession,
            onOpenQa: onOpenQa,
            onOpenNotifications: onOpenNotifications,
            onOpenHalt: onOpenHalt,
            onOpenSettings: onOpenSettings,
            onNewSession: onNewSession,
            onOpenBots: onOpenBots,
            onOpenSchedules: onOpenSchedules,
            onOpenUsage: onOpenUsage,
            onOpenAppUpdates: onOpenAppUpdates,
            onPair: onPair,
            bots: bots?.state.bots ?? [],
            confirmationsCount: board.state.titleCount,
            isOnline: !isUnreachable && !connection.state.requiresRepair,
            onOpenBot: onOpenBot,
            onCreateBot: onCreateBot,
            onCreateGroup: onCreateGroup
        ))
        .sheet(isPresented: $deviceUpdateMenuPresented, onDismiss: {
            closeHomeSheet("home-device-menu")
            executePendingDeviceUpdateAction()
        }) {
            DeviceUpdateMenuSheet(
                installed: appUpdates?.state.installed ?? InstalledAppIdentity.current(),
                availableVersion: appUpdates?.state.availableSnapshot?.latestVersion,
                activeHostLabel: connection.state.activeProfile?.label,
                isConnected: isConnected,
                needsAttention: isUnreachable || connection.state.requiresRepair,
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
                onOpenConnections: {
                    pendingDeviceUpdateAction = .openConnections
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
                        if openHomeSheet("home-materials") { browsingMaterials = true }
                    },
                    onSuggest: applyStarterDraft
                )
                .id(id)
                .padding(.top, AgentFlowSpace.u3)
            } else {
                HomeStartSection(
                    items: HomeStarterItem.defaultItems,
                    showStarters: suggestions && !orchestratorState.isSending,
                    idlePill: idlePill,
                    onTapPill: handlePillAction,
                    onSelectStarter: handleStarterItem,
                    width: width,
                    compactHeight: compact,
                    onOpenBots: nil
                )
                .padding(.top, compact ? AgentFlowSpace.u3 : AgentFlowLegacySpace.v40)
            }

            if let error = orchestratorState.errorMessage, !hasShellConnectionBanner {
                RefusalNoticeBanner(title: orchestratorState.errorTitleKo, detail: error)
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
                    bots: bots,
                    isExpanded: $attentionExpanded,
                    onOpenCard: onOpenCard,
                    onOpenConfirmations: onOpenConfirmations
                )
            }
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.bottom, AgentFlowSpace.u2)
        .frame(maxWidth: .infinity, minHeight: minHeight, alignment: orchestratorState.selectedProjectId == nil ? .center : .topLeading)
    }

    static func turnStateCaption(
        for message: OrchestratorMessage,
        isSessionActive: Bool
    ) -> String? {
        guard message.role == .user else { return nil }
        switch message.turnState {
        case .sent:
            return nil
        case .queued:
            return isSessionActive ? "답변이 끝나면 이어서 볼게요" : "아직 보내지 않았어요"
        case .cancelled:
            return message.hasAttachments
                ? "보내지 않은 말이에요. 첨부는 다시 골라 주세요."
                : "보내지 않은 말이에요."
        }
    }

    static func canRestoreUnsent(
        canEditWorkspace: Bool,
        isConnected: Bool,
        isUnreachable: Bool,
        estopActive: Bool
    ) -> Bool {
        canEditWorkspace && isConnected && !isUnreachable && !estopActive
    }

    private func conversationCanvas(
        boardState: BoardState,
        orchestratorState: OrchestratorState,
        isConnected: Bool,
        isUnreachable: Bool
    ) -> some View {
        let latestChoiceId = OrchestratorState.latestChoiceMessageId(in: orchestratorState.messages)
        let regularMessages = orchestratorState.messages.filter { !($0.role == .user && $0.turnState == .queued) }
        let queuedUserMessages = orchestratorState.messages.filter { $0.role == .user && $0.turnState == .queued }
        let isSessionActive = orchestratorState.isActiveTurn || orchestratorState.isSending || orchestratorState.isAwaitingReply
        let allowRestoreUnsent = Self.canRestoreUnsent(
            canEditWorkspace: connection.state.canEditWorkspace,
            isConnected: isConnected,
            isUnreachable: isUnreachable,
            estopActive: estopActive
        )
        let choiceBlocked = !canSubmit || orchestratorState.isSending || orchestratorState.showsThinkingIndicator

        return VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
            if isConnected && !boardState.attentionCards.isEmpty {
                HomeAttentionCardsSection(
                    cards: boardState.attentionCards,
                    totalAttentionCount: boardState.titleCount,
                    estopActive: estopActive,
                    bots: bots,
                    isExpanded: $attentionExpanded,
                    onOpenCard: onOpenCard,
                    onOpenConfirmations: onOpenConfirmations
                )
            }

            ForEach(regularMessages) { message in
                let isLatestAssistant = message.id == latestChoiceId
                Group {
                    if message.isError {
                        RefusalNoticeBanner(title: "실행 오류", detail: message.text)
                    } else if message.role == .user {
                        HomeUserBubble(
                            text: message.text,
                            turnState: message.turnState,
                            caption: Self.turnStateCaption(for: message, isSessionActive: isSessionActive),
                            restorableUnsentText: allowRestoreUnsent ? message.restorableUnsentText : nil,
                            onRestoreUnsent: allowRestoreUnsent ? { restoreText in
                                let nextDraft = SessionUnsentDraftPolicy.appendUnsentText(
                                    restoreText,
                                    to: orchestrator.state.composerText
                                )
                                orchestrator.send(.updateComposer(nextDraft))
                            } : nil
                        )
                    } else {
                        HomeAssistantProse(
                            text: message.text,
                            messageId: message.id,
                            genuiBlocksJson: message.genuiBlocksJson,
                            canChoose: isLatestAssistant && !choiceBlocked,
                            submittedBlockIds: orchestratorState.submittedChoiceBlockIds,
                            isSendingChoice: orchestratorState.isSending && orchestratorState.activeSendIsChoice,
                            onSelectChoice: { block, optionId in
                                guard let option = block.options.first(where: { $0.id == optionId }) else { return }
                                orchestrator.send(.submitChoice(option.title, blockId: block.id))
                            },
                            onCardReply: { block, text in
                                orchestrator.send(.submitChoice(text, blockId: block.id))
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

            ForEach(queuedUserMessages) { message in
                HomeUserBubble(
                    text: message.text,
                    turnState: message.turnState,
                    caption: Self.turnStateCaption(for: message, isSessionActive: isSessionActive)
                )
                .id(message.id)
            }

            if let error = orchestratorState.errorMessage, !hasShellConnectionBanner {
                RefusalNoticeBanner(title: orchestratorState.errorTitleKo, detail: error)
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
        if estopActive { return "전체 정지 중입니다." }
        if !connection.state.canEditWorkspace {
            if hasShellConnectionBanner && connection.state.activeProfile?.scope == .standard { return nil }
            return "연결 상태와 쓰기 권한을 확인하세요."
        }
        if pickedBotUnavailable {
            return bots?.state.isLoading == true ? "봇 목록을 확인하고 있어요." : "선택한 봇을 확인할 수 없어요. @로 다시 선택하세요."
        }
        if let name = orchestrator.state.selectedProjectName ?? parseHomeProjectDirective(orchestrator.state.composerText)?.projectName {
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
            if Self.canOpenProjectChooser(
                isConnected: connection.state.activeProfile != nil,
                hasProjectsStore: projects != nil,
                hasSelectableProjects: !(projects?.state.projects.isEmpty ?? true),
                hasSelectedProject: orchestrator.state.selectedProjectId != nil,
                isHostReachableOnline: isHostReachableOnline
            ) {
                focusComposerAfterTargetDismiss = false
                if openHomeSheet("home-choose-target") { choosingTarget = true }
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
            guard Self.canOpenProjectChooser(
                isConnected: connection.state.activeProfile != nil,
                hasProjectsStore: projects != nil,
                hasSelectableProjects: !(projects?.state.projects.isEmpty ?? true),
                hasSelectedProject: orchestrator.state.selectedProjectId != nil,
                isHostReachableOnline: isHostReachableOnline
            ), !orchestrator.state.isSending else { return }
            composerFocused = false
            focusComposerAfterTargetDismiss = false
            if openHomeSheet("home-choose-target") { choosingTarget = true }
        case .openMaterials:
            guard connection.state.activeProfile != nil, !orchestrator.state.isSending,
                  orchestrator.state.selectedProjectId != nil,
                  projects?.state.serverCapabilities.supportsProjectsMaterials == true else { return }
            if openHomeSheet("home-materials") { browsingMaterials = true }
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
            if openHomeSheet("home-device-menu") { deviceUpdateMenuPresented = true }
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
            onOpenDeviceSettings()
        case .openConnections:
            onOpenConnections()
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
            .background(cardShape.fill(palette.hov))
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.decisionCardGap)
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
                                        .fill(palette.sel)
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
            .background(cardShape.fill(palette.hov))
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.decisionCardGap)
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
            .background(cardShape.fill(palette.hov))
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.decisionCardGap)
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
                        .foregroundStyle(palette.fg)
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
            .background(cardShape.fill(palette.hov))
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.decisionCardGap)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("home-project-request-error")
        }
    }
}
