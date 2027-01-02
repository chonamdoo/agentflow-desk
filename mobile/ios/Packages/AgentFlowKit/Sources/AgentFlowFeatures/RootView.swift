import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

#if os(iOS)
private struct WindowControlsInset: UIViewRepresentable {
    @Binding var inset: CGFloat

    final class Reader: UIView {
        var report: ((CGFloat) -> Void)?
        private var measuredInset: CGFloat?

        override func didMoveToWindow() {
            super.didMoveToWindow()
            measure()
        }

        override func safeAreaInsetsDidChange() {
            super.safeAreaInsetsDidChange()
            measure()
        }

        override func layoutSubviews() {
            super.layoutSubviews()
            measure()
        }

        private func measure() {
            guard let window, let scene = window.windowScene else { return }
            let value = AgentFlowLayout.windowControlsInset(
                window: window.bounds.size,
                screen: scene.screen.bounds.size,
                top: window.safeAreaInsets.top
            )
            guard measuredInset != value else { return }
            measuredInset = value
            Task { @MainActor [weak self] in
                guard let self, self.measuredInset == value else { return }
                self.report?(value)
            }
        }
    }

    func makeUIView(context: Context) -> Reader {
        let reader = Reader()
        reader.isUserInteractionEnabled = false
        return reader
    }

    func updateUIView(_ reader: Reader, context: Context) {
        reader.report = { if inset != $0 { inset = $0 } }
    }
}
#endif

public struct RootView: View {
    @State private var controlsInset: CGFloat = 0
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    #if os(iOS)
    @Environment(\.verticalSizeClass) private var verticalSizeClass
    #endif
    @Bindable private var router: AppRouter
    @State private var projectNotes = ProjectNotes()
    @State private var projectDrawerPresented = false
    @State private var projectDrawerSearch = false
    @State private var confirmationsDrawerPresented = false
    @State private var confirmationsDrawerSearch = false
    @State private var createRoomPresented = false
    @State private var awaitingCreatedRoomNavigation = false
    @State private var keyboardVisible = false
    @State private var streamAttempt = 0
    @State private var inboxNeedsReload = false
    @State private var suppressPairingCancelOnDismiss = false
    private enum SidebarProjectAction: Identifiable {
        case work
        case newSession
        case addProject

        var id: Self { self }
    }

    private struct SidebarSheetsModifier: ViewModifier {
        @Environment(\.isHostReachableOnline) private var isHostReachableOnline
        let router: AppRouter
        let stores: AppStores
        @Binding var choosingFor: SidebarProjectAction?
        @Binding var showingRecent: Bool
        @Binding var searching: Bool
        let onOpenSession: (String, String, String) -> Void

        func body(content: Content) -> some View {
            content
                .sheet(
                    item: Binding(
                        get: { choosingFor },
                        set: { next in
                            if let next {
                                guard router.sheetCoordinator.presentSheet(id: "sidebar-project-\(next)") else { return }
                                choosingFor = next
                            } else {
                                if let current = choosingFor {
                                    router.sheetCoordinator.dismissSheet(id: "sidebar-project-\(current)")
                                }
                                choosingFor = nil
                            }
                        }
                    ),
                    onDismiss: {
                        if let current = choosingFor {
                            router.sheetCoordinator.dismissSheet(id: "sidebar-project-\(current)")
                        }
                        choosingFor = nil
                    }
                ) { action in
                    ProjectChooser(
                        store: stores.projects,
                        connection: stores.connection,
                        selected: nil,
                        home: false,
                        allowsAll: false,
                        initialAdding: action == .addProject
                    ) { project in
                        if let project {
                            switch action {
                            case .work:
                                if project.isGeneralProject {
                                    router.generalRedirectNotice = ProjectPage.generalTabRedirectMessage
                                    router.selectedTab = .projects
                                    router.projectDetailId = project.id
                                } else {
                                    router.push(.projectDiff(projectId: project.id))
                                }
                            case .newSession: router.push(.newProjectSession(projectId: project.id, projectName: project.name))
                            case .addProject:
                                router.projectDetailId = project.id
                                stores.projects.send(.selectProject(project.id))
                                router.selectedTab = .projects
                            }
                        }
                    }
                    .environment(\.isHostReachableOnline, isHostReachableOnline)
                    .onDisappear {
                        router.sheetCoordinator.dismissSheet(id: "sidebar-project-\(action)")
                    }
                }
                .sheet(
                    isPresented: Binding(
                        get: { showingRecent },
                        set: { next in
                            if next {
                                guard router.sheetCoordinator.presentSheet(id: "sidebar-recent") else { return }
                                showingRecent = true
                            } else {
                                router.sheetCoordinator.dismissSheet(id: "sidebar-recent")
                                showingRecent = false
                            }
                        }
                    ),
                    onDismiss: {
                        router.sheetCoordinator.dismissSheet(id: "sidebar-recent")
                        showingRecent = false
                    }
                ) {
                    RecentSessionsSheet(
                        projects: stores.projects,
                        workspaceContext: ProjectWorkspaceContext(
                            notifications: stores.notifications.state.items,
                            readNotificationIds: stores.notifications.state.readIds,
                            lastReadAt: stores.notifications.state.lastReadAt,
                            approvals: stores.inbox.state.approvals,
                            estopActive: stores.halt.state.estop.active
                        ),
                        onOpenSession: { project, session in
                            router.sheetCoordinator.dismissSheet(id: "sidebar-recent")
                            showingRecent = false
                            onOpenSession(project.id, project.name, session.id)
                        },
                        onClose: {
                            router.sheetCoordinator.dismissSheet(id: "sidebar-recent")
                            showingRecent = false
                        }
                    )
                    .onDisappear {
                        router.sheetCoordinator.dismissSheet(id: "sidebar-recent")
                    }
                }
                #if os(iOS)
                .fullScreenCover(
                    isPresented: Binding(
                        get: { searching },
                        set: { next in
                            if next {
                                guard router.sheetCoordinator.presentSheet(id: "sidebar-search") else { return }
                                searching = true
                            } else {
                                router.sheetCoordinator.dismissSheet(id: "sidebar-search")
                                searching = false
                            }
                        }
                    ),
                    onDismiss: {
                        router.sheetCoordinator.dismissSheet(id: "sidebar-search")
                        searching = false
                    }
                ) {
                    TranscriptSearch(store: stores.projects, connection: stores.connection) { session, project in
                        router.sheetCoordinator.dismissSheet(id: "sidebar-search")
                        searching = false
                        onOpenSession(project.id, project.name, session.id)
                    }
                    .onDisappear {
                        router.sheetCoordinator.dismissSheet(id: "sidebar-search")
                    }
                }
                #else
                .sheet(
                    isPresented: Binding(
                        get: { searching },
                        set: { next in
                            if next {
                                guard router.sheetCoordinator.presentSheet(id: "sidebar-search") else { return }
                                searching = true
                            } else {
                                router.sheetCoordinator.dismissSheet(id: "sidebar-search")
                                searching = false
                            }
                        }
                    ),
                    onDismiss: {
                        router.sheetCoordinator.dismissSheet(id: "sidebar-search")
                        searching = false
                    }
                ) {
                    TranscriptSearch(store: stores.projects, connection: stores.connection) { session, project in
                        router.sheetCoordinator.dismissSheet(id: "sidebar-search")
                        searching = false
                        onOpenSession(project.id, project.name, session.id)
                    }
                    .onDisappear {
                        router.sheetCoordinator.dismissSheet(id: "sidebar-search")
                    }
                }
                #endif
        }
    }

    @State private var layoutState = NaraLayoutFoldState()
    @State private var shellSize: CGSize = .zero
    @State private var hasExpandedQuestionDock = false
    @State private var sidebarShowingRecent = false
    @State private var sidebarSearching = false
    @State private var sidebarChoosingFor: SidebarProjectAction?
    @State private var sidebarPinErrorMessage: String?
    @State private var hostCliUpdateAvailable = false
    @State private var hostCliUpdateGeneration: UInt64 = 0
    @State private var overviewModel = OverviewPanelModel()
    @State private var overviewHostSwitcherPresented = false
    @State private var pendingOpenPairingFromHostSwitcher = false
    @State private var pendingAgentTarget: (target: SessionAgentTarget, nonce: Int)?
    @State private var pendingAgentTargetNonce = 0
    @AppStorage("desk.appearance") private var appearance = "system"
    private let stores: AppStores

    private var isOnChat: Bool {
        switch router.selectedTab {
        case .home:
            guard let last = router.homePath.last else { return true }
            switch last {
            case .projectSession, .newProjectSession:
                return true
            default:
                return false
            }
        case .projects:
            guard let last = router.projectsPath.last else { return false }
            switch last {
            case .projectSession, .newProjectSession:
                return true
            default:
                return false
            }
        case .confirmations, .bots:
            return false
        }
    }

    private var activeSessionContext: (projectId: String, projectName: String, sessionId: String, title: String)? {
        let route: AppRoute?
        switch router.selectedTab {
        case .home: route = router.homePath.last
        case .projects: route = router.projectsPath.last
        case .confirmations, .bots: route = nil
        }
        if case .projectSession(let projectId, let sessionId, let projectName, let initialTitle)? = route {
            return (projectId: projectId, projectName: projectName, sessionId: sessionId, title: initialTitle)
        }
        return nil
    }

    private var isVerticalSizeCompact: Bool {
        #if os(iOS)
        return verticalSizeClass == .compact
        #else
        return false
        #endif
    }

    public init(router: AppRouter, stores: AppStores) {
        self.router = router
        self.stores = stores
    }

    private var hostResourcesStreamKey: String? {
        guard stores.shouldPoll, let profileId = stores.connection.state.activeProfile?.id else {
            return nil
        }
        return "\(profileId):\(stores.connection.state.pairedGeneration):\(streamAttempt)"
    }

    private var isHostLinkLineVisible: Bool {
        stores.connection.state.activeProfile != nil
            && !stores.connection.state.requiresRepair
            && stores.hostLink.phase != .connected
    }

    private func retryHostLink() {
        stores.hostLink.retry()
        stores.probeRealtimeConnection()
        streamAttempt += 1
        stores.refreshAll()
    }

    private var workspaceStreamTaskId: String? {
        guard scenePhase == .active else { return nil }
        return hostResourcesStreamKey
    }

    private var snapshotPollTaskId: String {
        "\(scenePhase == .active)-\(stores.shouldPoll)-\(stores.hostLink.isRealtimeOpen)-\(stores.connection.state.activeProfile?.id ?? "")"
    }

    @MainActor
    private func runRootSnapshotPoll() async {
        guard scenePhase == .active, stores.shouldPoll else { return }
        await Self.runSnapshotPollLoop(
            isRealtimeOpen: stores.hostLink.isRealtimeOpen,
            onCheckStaleness: {
                guard scenePhase == .active, stores.shouldPoll else { return }
                stores.hostResources.send(.checkStaleness())
            },
            refresh: {
                guard scenePhase == .active, stores.shouldPoll else { return }
                stores.refreshData()
            }
        )
    }

    @MainActor
    private func runWorkspaceStream() async {
        guard scenePhase == .active, stores.shouldPoll, stores.connection.state.activeProfile != nil else { return }
        for await event in stores.roomRealtimeClient.streamWorkspaceEvents() {
            if Task.isCancelled { break }
            stores.handleWorkspaceRealtimeEvent(event)
        }
    }

    @MainActor
    private func runInboxStream() async {
        inboxNeedsReload = false
        guard stores.connection.state.activeProfile != nil else { return }
        for await _ in stores.roomRealtimeClient.streamInboxEvents() {
            if Task.isCancelled { break }
            stores.notifications.send(.load)
            if stores.inbox.state.isLoading {
                inboxNeedsReload = true
            } else {
                stores.inbox.send(.load)
            }
            stores.board.send(.load)
        }
    }

    private var isHostUnreachable: Bool {
        let state = stores.connection.state
        guard state.activeProfile != nil, !state.requiresRepair else { return false }
        if state.health?.ok == false { return true }
        return state.health == nil
            && !state.isCheckingHealth
            && state.errorMessage != nil
    }

    private var isHostReachableOnline: Bool {
        stores.networkReachability.isOnline
            && !stores.connection.state.requiresRepair
            && !isHostUnreachable
            && stores.hostLink.phase == .connected
    }

    @MainActor
    private func runAccountFailoverStream() async {
        guard stores.shouldPoll, stores.connection.state.activeProfile != nil else { return }
        for await event in stores.roomRealtimeClient.streamAccountFailoverEvents() {
            stores.accountFailover.send(.receivedRealtime(event))
        }
    }

    private var hostCliUpdateTaskId: String {
        "\(stores.connection.state.activeProfile?.id ?? "")|\(stores.connection.state.pairedGeneration)|\(stores.networkReachability.isOnline)|\(stores.connection.state.requiresRepair)|\(isHostUnreachable)|\(stores.hostLink.phase)|\(stores.appUpdates.state.alertsEnabled)|\(scenePhase == .active)"
    }

    @MainActor
    private func refreshHostCliUpdateAvailability() async {
        hostCliUpdateGeneration &+= 1
        let generation = hostCliUpdateGeneration
        hostCliUpdateAvailable = false
        guard stores.appUpdates.state.alertsEnabled,
              isHostReachableOnline,
              let requestedHostId = stores.connection.state.activeProfile?.id,
              let workspace = stores.connection.state.workspace else {
            return
        }
        let requestedPairedGeneration = stores.connection.state.pairedGeneration
        let hasUpdate = await workspace.hasConfirmedCliUpdateForNotice()
        guard !Task.isCancelled,
              generation == hostCliUpdateGeneration,
              stores.appUpdates.state.alertsEnabled,
              isHostReachableOnline,
              stores.connection.state.activeProfile?.id == requestedHostId,
              stores.connection.state.pairedGeneration == requestedPairedGeneration else {
            if generation == hostCliUpdateGeneration {
                hostCliUpdateAvailable = false
            }
            return
        }
        hostCliUpdateAvailable = hasUpdate
    }

    private func handleInboxLoadingChanged(wasLoading: Bool, isLoading: Bool) {
        if wasLoading, !isLoading, inboxNeedsReload, stores.connection.state.activeProfile != nil {
            inboxNeedsReload = false
            stores.inbox.send(.load)
        }
    }

    @MainActor
    private func runHostResourcesStream() async {
        guard stores.shouldPoll, let hostId = stores.connection.state.activeProfile?.id else { return }
        var sawInitialHostResync = streamAttempt > 0
        for await event in stores.roomRealtimeClient.streamHostResourcesEvents() {
            if Task.isCancelled { break }
            stores.hostLink.receive(event)
            Self.handleHostResourcesEvent(
                event,
                hostId: hostId,
                sawInitialHostResync: &sawInitialHostResync,
                sendHostResources: { stores.hostResources.send($0) },
                shouldPoll: stores.shouldPoll,
                refreshData: { stores.refreshData() },
                recheckHealthIfNeeded: {
                    if AppStores.shouldRecheckHealthOnRecovery(stores.connection.state) {
                        stores.connection.send(.checkHealth)
                    }
                }
            )
        }
    }

    public var body: some View {
        ZStack {
            GeometryReader { fullGeometry in
                Color.clear
                    .onChange(of: fullGeometry.size, initial: true) { _, next in
                        if next.width > 0, next.height > 0, shellSize != next {
                            shellSize = next
                        }
                    }
            }
            .ignoresSafeArea(.keyboard)
            .allowsHitTesting(false)
            .accessibilityHidden(true)

            GeometryReader { geometry in
                let resolvedSize = NaraViewportKey.preferredSize(
                    ignoringKeyboard: shellSize,
                    fallback: geometry.size
                )
                let viewport = NaraViewportKey(
                    width: resolvedSize.width,
                    height: resolvedSize.height,
                    isVerticalSizeCompact: isVerticalSizeCompact
                )
                let tier = NaraLayoutTier.resolve(
                    width: viewport.width,
                    height: viewport.height,
                    isVerticalSizeCompact: viewport.isVerticalSizeCompact
                )
                let isCompactLandscape = NaraLayoutTier.isCompactLandscape(
                    height: viewport.height,
                    isVerticalSizeCompact: viewport.isVerticalSizeCompact
                )
                shell(
                    layout: AgentFlowTabLayout(windowWidth: resolvedSize.width),
                    tier: tier,
                    isCompactLandscape: isCompactLandscape,
                    containerSize: resolvedSize
                )
                .onChange(of: viewport, initial: true) { _, next in
                    layoutState.resize(
                        width: next.width,
                        height: next.height,
                        isVerticalSizeCompact: next.isVerticalSizeCompact,
                        isOnChat: isOnChat
                    )
                }
                .onPreferenceChange(NaraExpandedQuestionDockPreferenceKey.self) { expanded in
                    hasExpandedQuestionDock = expanded
                }
                .environment(\.naraLayoutTier, tier)
                .environment(\.naraIsCompactLandscape, isCompactLandscape)
            }
        }
        .padding(.top, controlsInset)
        #if os(iOS)
        .background {
            if #available(iOS 26.0, *), UIDevice.current.userInterfaceIdiom == .pad {
                WindowControlsInset(inset: $controlsInset)
            }
        }
        #endif
        .environment(projectNotes)
        .environment(\.deskRealtimeSignals, stores.realtimeSignals.snapshot)
        .environment(\.naraSheetCoordinator, router.sheetCoordinator)
        .environment(\.naraMotionPausedAt, isHostLinkLineVisible ? stores.hostLink.pausedAt : nil)
        .environment(
            \.searchHitHost,
            SearchHitHost(
                stores: stores,
                onOpenProjectDiff: { targetProjectId in
                    router.push(.projectDiff(projectId: targetProjectId))
                },
                onOpenHostSwitcher: {
                    openOverviewHostSwitcher()
                }
            )
        )
        .environment(
            \.projectWorkspaceContext,
            ProjectWorkspaceContext(
                notifications: stores.notifications.state.items,
                readNotificationIds: stores.notifications.state.readIds,
                lastReadAt: stores.notifications.state.lastReadAt,
                approvals: stores.inbox.state.approvals,
                estopActive: stores.halt.state.estop.active
            )
        )
        .providerDirectory(from: stores.connection)
        .worktreeConflictSource(from: stores.connection)
        .modifier(HostLinkTracking(stores: stores))
        .onChange(of: HostDraftScope(stores.connection.state), initial: true) { previous, scope in
            if previous != scope {
                router.reconcileProjects([])
            }
            projectNotes.select(scope)
        }
    }

    private func botStack(visibility: RootShellVisibility) -> some View {
        let back: (() -> Void)? = visibility == .botsBack ? { router.leaveCompactBots() } : nil
        return NavigationStack(path: $router.botsPath) {
            ThreadsView(
                bots: stores.bots,
                connection: stores.connection,
                estopActive: stores.halt.state.estop.active,
                onBack: back,
                onOpenBot: { bot in
                    stores.bots.send(.selectBot(bot.id))
                    router.botsPath.append(.botThread(botId: bot.id, botName: bot.displayName, runId: bot.activeRunId))
                },
                onOpenRoom: { room in
                    router.botsPath.append(.roomDetail(roomId: room.id, roomName: room.name))
                },
                onOpenSchedules: {
                    router.pendingScheduleRoutineId = nil
                    router.botsPath.append(.schedules)
                },
                onOpenCatalog: {
                    router.botsPath.append(.botCatalog)
                },
                onOpenHealthStudio: {
                    router.botsPath.append(.healthStudio)
                },
                onDeleteBot: { botId in
                    stores.bots.send(.deleteBot(botId: botId))
                },
                onPair: { router.isPairingPresented = true }
            )
            .navigationDestination(for: AppRoute.self, destination: destination)
        }
    }

    private func openProjects() {
        router.projectDetailId = nil
        router.projectsPath = []
        router.selectedTab = .projects
    }

    private func openProjectSession(_ projectId: String, _ projectName: String, _ sessionId: String) {
        let project = projectId.isEmpty ? nil : stores.projects.state.projects.first { $0.id == projectId }
        let session = project?.sessions.first { $0.id == sessionId }
            ?? stores.projects.state.projectlessSessions.first { $0.id == sessionId }
        router.recordLastProjectSession(
            hostId: stores.connection.state.activeProfile?.id,
            projectId: projectId,
            sessionId: sessionId
        )
        router.push(
            .projectSession(
                projectId: projectId,
                sessionId: sessionId,
                projectName: projectName,
                initialTitle: session?.title ?? "\(projectName) PM"
            )
        )
    }

    private func openBots() {
        router.botsPath = []
        router.selectedTab = .bots
    }

    private func projectsView(selection: Binding<String?>, work: Bool, layout: AgentFlowTabLayout = .phone) -> some View {
        EvidenceListView(
            board: stores.board,
            selectedProjectId: selection,
            work: work,
            layout: layout,
            projects: stores.projects,
            connection: stores.connection,
            qaPendingCount: stores.qa.state.awaitingApprovalCount,
            estopActive: stores.halt.state.estop.active,
            unreadCount: stores.notifications.state.unreadCount,
            hasShellConnectionBanner: stores.connection.state.requiresRepair || isHostLinkLineVisible,
            onOpen: open,
            onOpenSession: { session, project in
                router.recordLastProjectSession(
                    hostId: stores.connection.state.activeProfile?.id,
                    projectId: project.id,
                    sessionId: session.id
                )
                router.push(
                    .projectSession(
                        projectId: project.id,
                        sessionId: session.id,
                        projectName: project.name,
                        initialTitle: session.title
                    )
                )
            },
            onAttachMaterialToHome: stores.halt.state.estop.active ? nil : { project, draft in
                guard !stores.halt.state.estop.active, stores.connection.state.canEditWorkspace else { return }
                router.markStartupRestoreHandled(for: stores.connection.state.activeProfile?.id)
                stores.orchestrator.send(.selectProjectTarget(id: project.id, name: project.name))
                stores.orchestrator.send(.attachMaterial(draft))
                selection.wrappedValue = nil
                router.selectedTab = .home
            },
            onNewSession: { project in
                router.push(
                    .newProjectSession(
                        projectId: project.id,
                        projectName: project.name
                    )
                )
            },
            onOpenQa: { router.push(.qaList) },
            onOpenDrawer: { projectDrawerPresented = true },
            onStartWithoutProject: {
                stores.orchestrator.send(.selectProjectTarget(id: nil, name: nil))
                router.startWithoutProject()
            },
            onPair: { router.isPairingPresented = true }
        )
    }

    private func shellContent(
        layout: AgentFlowTabLayout,
        tier: NaraLayoutTier,
        isCompactLandscape: Bool,
        containerSize: CGSize,
        visibility: RootShellVisibility,
        palette: AgentFlowPalette
    ) -> some View {
        let sidebarWidth = tier.sidebarWidth(containerWidth: containerSize.width)
        let hidesTabsForCompactQuestion = isCompactLandscape && isOnChat && hasExpandedQuestionDock
        let showsTabs = visibility == .tabs && tier == .phone && !hidesTabsForCompactQuestion
        let rightPanelId = layoutState.effectiveRightPanelId
        let showsAdaptiveStrip = Self.showsAdaptiveControlStrip(
            tier: tier,
            isOnChat: isOnChat,
            hidesTabsForCompactQuestion: hidesTabsForCompactQuestion,
            rightPanelOpen: rightPanelId != nil
        )
        let isPhoneRightPanelVisible = Self.isPhoneRightPanelVisible(
            tier: tier,
            rightPanelOpen: rightPanelId != nil
        )
        let coversMainWithOverlay = (tier == .narrow && layoutState.isLeftDrawerOpen)
            || (!tier.docksRightPanelInline && tier != .phone && rightPanelId != nil)

        return ZStack(alignment: .leading) {
            HStack(spacing: 0) {
                if let sidebarWidth {
                    adaptiveSidebar(presentation: .rail)
                        .frame(width: sidebarWidth)
                    Rectangle()
                        .fill(palette.line)
                        .frame(width: AgentFlowBorder.hairline)
                }

                VStack(spacing: 0) {
                    if showsAdaptiveStrip {
                        adaptiveControlStrip(tier: tier, rightPanelOpen: rightPanelId != nil, palette: palette)
                    }
                    ZStack {
                        VStack(spacing: 0) {
                            topShellBanner
                            tabContent(layout: layout, visibility: visibility)
                                .frame(maxWidth: .infinity, maxHeight: .infinity)
                            if showsTabs {
                                AgentFlowTabBar(
                                    selection: router.selectedTab == .home && stores.orchestrator.state.selectedProjectId != nil ? .projects : router.selectedTab,
                                    layout: layout,
                                    confirmationsBadgeCount: stores.board.state.titleCount
                                ) { tab in
                                    if tab == .home, stores.orchestrator.state.selectedProjectId != nil,
                                       !stores.orchestrator.state.isSending {
                                        stores.orchestrator.send(.selectProjectTarget(id: nil, name: nil))
                                    }
                                    router.selectedTab = tab
                                }
                            }
                        }
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .accessibilityHidden(isPhoneRightPanelVisible)

                        if isPhoneRightPanelVisible, let panelId = rightPanelId {
                            adaptiveRightPanelContent(panelId: panelId, palette: palette, showCloseButton: false)
                                .frame(maxWidth: .infinity, maxHeight: .infinity)
                                .transition(.move(edge: .trailing))
                                .zIndex(1)
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)

                if tier.docksRightPanelInline, let panelId = rightPanelId {
                    Rectangle()
                        .fill(palette.line)
                        .frame(width: AgentFlowBorder.hairline)
                    adaptiveRightPanelContent(panelId: panelId, palette: palette)
                        .frame(width: tier.rightPanelWidth(containerWidth: containerSize.width))
                }
            }
            .accessibilityHidden(coversMainWithOverlay)

            if tier == .narrow && layoutState.isLeftDrawerOpen {
                let drawerWidth = min(NaraLayoutTier.drawerMaxWidth, max(0, containerSize.width - NaraLayoutTier.narrowOverlayMargin))
                ZStack(alignment: .leading) {
                    palette.scrim
                        .ignoresSafeArea()
                        .onTapGesture {
                            layoutState.setLeftDrawerOpen(false)
                        }
                        .accessibilityLabel("대화 목록 닫기")
                        .accessibilityAddTraits(.isButton)
                        .accessibilityAction {
                            layoutState.setLeftDrawerOpen(false)
                        }
                        .padding(.leading, drawerWidth)
                    adaptiveSidebar(presentation: .overlayDrawer)
                        .frame(width: drawerWidth)
                        .transition(.move(edge: .leading))
                }
                .zIndex(2)
            }

            if !tier.docksRightPanelInline && tier != .phone,
               let panelId = rightPanelId {
                ZStack(alignment: .trailing) {
                    palette.scrim
                        .ignoresSafeArea()
                        .onTapGesture {
                            layoutState.closeRightPanel()
                        }
                        .accessibilityLabel("패널 닫기")
                        .accessibilityAddTraits(.isButton)
                        .accessibilityAction {
                            layoutState.closeRightPanel()
                        }
                    adaptiveRightPanelContent(panelId: panelId, palette: palette, showCloseButton: true)
                        .frame(width: tier.rightPanelWidth(containerWidth: containerSize.width))
                        .transition(.move(edge: .trailing))
                }
                .zIndex(3)
            }
        }
        .accessibilityHidden(router.isUsagePresented)
    }

    private var usageSheetHost: some View {
        UsageSheetHostView(
            router: router,
            store: stores.usage,
            connection: stores.connection,
            isOnline: stores.networkReachability.isOnline,
            hostLinkPhase: stores.hostLink.phase,
            hostLinkName: hostLinkName,
            hostLinkLastConfirmedAt: stores.hostLink.state.lastConfirmedAt,
            onRetryConnection: retryHostLink
        )
    }

    private var linkNoticeAlertPresented: Binding<Bool> {
        Binding(
            get: { !router.isPairingPresented && router.linkNotice != nil },
            set: { if !$0 { router.linkNotice = nil } }
        )
    }

    private func shellWithPresentation(
        layout: AgentFlowTabLayout,
        tier: NaraLayoutTier,
        isCompactLandscape: Bool,
        containerSize: CGSize,
        visibility: RootShellVisibility,
        palette: AgentFlowPalette
    ) -> some View {
        shellContent(
            layout: layout,
            tier: tier,
            isCompactLandscape: isCompactLandscape,
            containerSize: containerSize,
            visibility: visibility,
            palette: palette
        )
        .background {
            usageSheetHost
        }
        .modifier(SidebarSheetsModifier(
            router: router,
            stores: stores,
            choosingFor: $sidebarChoosingFor,
            showingRecent: $sidebarShowingRecent,
            searching: $sidebarSearching,
            onOpenSession: openProjectSession
        ))
        .screenBackground(palette, surface: router.selectedTab == .home ? palette.homeCanvas : palette.bg, regions: .all)
        .onChange(of: stores.projects.state.projects, initial: true) { _, projects in
            router.reconcileProjects(Set(projects.map(\.id)))
            if stores.projects.state.loadedRevision > 0 {
                router.markHostProjectsLoaded(
                    hostId: stores.connection.state.activeProfile?.id,
                    projects: projects
                )
            }
        }
        .onChange(of: stores.projects.state.loadedRevision, initial: true) { _, revision in
            guard revision > 0 else { return }
            router.markHostProjectsLoaded(
                hostId: stores.connection.state.activeProfile?.id,
                projects: stores.projects.state.projects
            )
        }
        .onChange(of: router.selectedTab) { _, tab in
            layoutState.didChangeConversation()
            if tab == .home {
                router.openLastProjectSessionIfNeeded(
                    hostId: stores.connection.state.activeProfile?.id,
                    projects: stores.projects.state.projects
                )
            }
        }
        .onChange(of: router.homePath.isEmpty) { _, isEmpty in
            if isEmpty, router.selectedTab == .home {
                router.openLastProjectSessionIfNeeded(
                    hostId: stores.connection.state.activeProfile?.id,
                    projects: stores.projects.state.projects
                )
            }
        }
        .onChange(of: router.homePath) { oldPath, newPath in
            if oldPath != newPath {
                layoutState.didChangeConversation()
            }
        }
        .onChange(of: router.projectsPath) { oldPath, newPath in
            if oldPath != newPath {
                layoutState.didChangeConversation()
            }
        }
        .environment(\.composerUsageSource, stores.connection.state.activeProfile.map {
            ComposerUsageSource(
                profile: $0,
                repository: stores.composerModelRepository,
                compactionRepository: stores.composerModelRepository,
                estopActive: stores.halt.state.estop.active,
                hostMode: stores.hostMode.state.status?.mode,
                workspace: stores.connection.state.workspace,
                generation: stores.connection.state.pairedGeneration,
                isConnected: !stores.connection.state.requiresRepair
            )
        })
        .environment(
            \.composerAccountDirectory,
            ComposerAccountDirectory(
                accounts: stores.accountFailover.state.snapshot.accounts,
                hasLoaded: stores.accountFailover.state.hasLoadedSnapshot
            )
        )
        .screenBackground(palette)
        .preferredColorScheme(appearance == "light" ? .light : appearance == "dark" ? .dark : nil)
    }

    private func shell(
        layout: AgentFlowTabLayout,
        tier: NaraLayoutTier = .phone,
        isCompactLandscape: Bool = false,
        containerSize: CGSize = .zero
    ) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let visibility = router.shellVisibility(layout: layout, keyboardVisible: keyboardVisible)

        return shellWithPresentation(
            layout: layout,
            tier: tier,
            isCompactLandscape: isCompactLandscape,
            containerSize: containerSize,
            visibility: visibility,
            palette: palette
        )
        #if canImport(UIKit)
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in
            withAnimation(reduceMotion ? nil : AgentFlowMotion.quickSpring) {
                keyboardVisible = true
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in
            withAnimation(reduceMotion ? nil : AgentFlowMotion.quickSpring) {
                keyboardVisible = false
            }
        }
        #endif
        .sheet(isPresented: $router.isPairingPresented, onDismiss: {
            if suppressPairingCancelOnDismiss {
                suppressPairingCancelOnDismiss = false
                return
            }
            stores.connection.send(.cancelPendingPairing)
            if stores.connection.state.activeProfile != nil {
                router.markDeviceRegistered()
                stores.refreshAll()
            } else if router.isFirstRunPairingActive {
                router.skipFirstRunPairing()
            }
            openPendingAppLink()
        }) {
            PairingFlowView(
                connection: stores.connection,
                hardwareSecureEnclaveAvailable: stores.isHardwareSecureEnclaveAvailable,
                showsLaterAction: router.isFirstRunPairingActive,
                onSkipForNow: {
                    router.skipFirstRunPairing()
                },
                onRegisterBiometrics: stores.registerBiometrics,
                onRequestNotifications: stores.requestNotificationPermission,
                onClose: {
                    if stores.connection.state.activeProfile != nil {
                        router.markDeviceRegistered()
                    } else if router.isFirstRunPairingActive {
                        router.skipFirstRunPairing()
                    }
                    router.isPairingPresented = false
                    stores.refreshAll()
                }
            )
            .presentationCornerRadius(AgentFlowRadius.xl2)
        }
        .task {
            stores.notificationTaps.attach { router.handleNotificationTap($0) }
            stores.refreshAll()
        }
        .onChange(of: router.appLinkRequests, initial: true) { _, _ in
            if router.pendingAppLink?.deviceId != nil, stores.connection.state.devicesError != nil {
                stores.connection.send(.loadDevices)
            }
            openPendingAppLink()
        }
        .onChange(of: router.linkNavigationEpoch) { _, _ in
            projectDrawerPresented = false
            #if canImport(UIKit)
            let reopenPairing = router.isPairingPresented
            var scheduledPairingReopen = false
            for scene in UIApplication.shared.connectedScenes {
                guard let windowScene = scene as? UIWindowScene else { continue }
                for window in windowScene.windows where window.isKeyWindow {
                    if let presented = window.rootViewController?.presentedViewController,
                       !(presented is UIAlertController) {
                        if reopenPairing && !scheduledPairingReopen {
                            scheduledPairingReopen = true
                            let dismissedEpoch = router.linkNavigationEpoch
                            suppressPairingCancelOnDismiss = true
                            router.isPairingPresented = false
                            window.rootViewController?.dismiss(animated: false) {
                                Task { @MainActor in
                                    suppressPairingCancelOnDismiss = false
                                    if router.linkNavigationEpoch == dismissedEpoch {
                                        router.isPairingPresented = true
                                    }
                                }
                            }
                        } else {
                            window.rootViewController?.dismiss(animated: false)
                        }
                    }
                }
            }
            #endif
        }
        .onChange(of: stores.connection.state.hasCheckedDevices) { _, _ in
            router.activeHostId = stores.connection.state.activeProfile?.id
            openPendingAppLink()
        }
        .onChange(of: stores.connection.state.hasLoadedProfiles, initial: true) { _, _ in
            router.activeHostId = stores.connection.state.activeProfile?.id
            openPendingAppLink()
            router.evaluateFirstRunPairing(connection: stores.connection.state)
        }
        .alert(
            "링크를 열 수 없습니다",
            isPresented: linkNoticeAlertPresented
        ) {
            Button("확인", role: .cancel) {}
        } message: {
            Text(router.linkNotice ?? "")
        }
        .onChange(of: stores.connection.state.activeProfile?.scope) { _, _ in
            stores.syncSessionScope()
        }
        .onChange(of: stores.connection.state.pairedGeneration) { _, _ in
            stores.resetRoomConnection()
            stores.resetBotConnection()
            stores.projectSession.send(.resetForConnectionChange)
            stores.accountFailover.send(.resetForConnectionChange)
            overviewModel.reset(sessionId: nil, hostId: stores.connection.state.activeProfile?.id)
            stores.syncConnectionBoundary()
            if stores.connection.state.activeProfile != nil {
                stores.bots.send(.load)
            }
        }
        .onChange(of: stores.connection.state.activeProfile) { old, new in
            stores.syncConnectionBoundary()
            if old?.id != new?.id || old?.baseURL != new?.baseURL || old?.environmentId != new?.environmentId {
                stores.resetRoomConnection()
            }
            if old?.id == new?.id, old?.environmentId == new?.environmentId, old?.baseURL != new?.baseURL {
                stores.resetBotConnection()
                stores.bots.send(.load)
            }
        }
        .onChange(of: stores.connection.state.activeProfile?.id, initial: true) { previousProfileId, nextProfileId in
            router.activeHostId = nextProfileId
            if nextProfileId != nil {
                router.markDeviceRegistered()
            }
            if previousProfileId != nil, previousProfileId != nextProfileId {
                router.leavePreviousComputer()
                router.resetStartupRestore(for: nextProfileId)
                overviewHostSwitcherPresented = false
                sidebarShowingRecent = false
                sidebarSearching = false
                sidebarChoosingFor = nil
                createRoomPresented = false
                if nextProfileId != nil {
                    router.isPairingPresented = false
                }
            }
            if previousProfileId != nextProfileId {
                stores.projects.send(.resetForConnectionChange)
                stores.projectSession.send(.resetForConnectionChange)
                stores.accountFailover.send(.resetForConnectionChange)
                overviewModel.reset(sessionId: nil, hostId: nextProfileId)
            }
            if nextProfileId != nil, previousProfileId != nextProfileId {
                stores.projects.send(.load)
            }
            stores.syncConnectionBoundary()
            stores.syncPushRegistration()
            if nextProfileId != nil, previousProfileId != nextProfileId {
                stores.orchestrator.send(.load)
                stores.bots.send(.load)
                stores.bots.send(.loadResumableSessions)
            }
            openPendingAppLink()
        }
        .onChange(of: stores.connection.state.activeProfile?.environmentId) { _, _ in
            stores.syncConnectionBoundary()
        }
        .onChange(of: stores.connection.state.requiresRepair) { _, _ in
            stores.syncConnectionBoundary()
        }
        .onChange(of: stores.halt.state.estop.active) { _, _ in
            stores.cancelApprovalDecisionsIfBlocked()
        }
        .onChange(of: stores.hostMode.state.status?.mode) { _, _ in
            stores.cancelApprovalDecisionsIfBlocked()
        }
        .task(id: hostResourcesStreamKey) {
            await runAccountFailoverStream()
        }
        .task(id: "inbox-rt-\(stores.connection.state.activeProfile?.id ?? "")") {
            await runInboxStream()
        }
        .onChange(of: stores.inbox.state.isLoading) { wasLoading, isLoading in
            handleInboxLoadingChanged(wasLoading: wasLoading, isLoading: isLoading)
        }
        .task(id: workspaceStreamTaskId) {
            await runWorkspaceStream()
        }
        .onChange(of: stores.connection.state.activeProfile?.id, initial: true) { _, hostId in
            stores.hostResources.send(.syncActiveHost(hostId: hostId))
        }
        .task(id: hostResourcesStreamKey) {
            await runHostResourcesStream()
        }
        .modifier(HostHealthRecoveryModifier(stores: stores))
        .task(id: hostCliUpdateTaskId) {
            await refreshHostCliUpdateAvailability()
        }
        .modifier(
            UpdateNoticeEnvironmentModifier(
                hostCliUpdateAvailable: hostCliUpdateAvailable && stores.appUpdates.state.alertsEnabled && isHostReachableOnline,
                isHostReachableOnline: isHostReachableOnline
            )
        )
        .onChange(of: stores.connection.state.requiresRepair) { _, requiresRepair in
            if requiresRepair {
                stores.hostResources.send(.setOffline(true))
            }
        }
        .background(
            AccountFailoverLimitSheetHost(store: stores.accountFailover) {
                router.push(.settings)
            }
        )
        .task(id: snapshotPollTaskId) {
            await runRootSnapshotPoll()
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active, stores.shouldPoll {
                stores.refreshData()
                stores.syncPushRegistration()
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: .NSSystemTimeZoneDidChange)) { _ in
            if stores.shouldPoll {
                stores.syncPushRegistration()
            }
        }
        .onChange(of: stores.bots.state.acceptedSubmissions) { _, _ in
            stores.refreshData()
        }
        .onChange(of: stores.inbox.state.handledRevision) { _, _ in
            stores.refreshData()
        }
        .onChange(of: stores.bots.state.lastDeletedBotId) { _, deletedBotId in
            guard let deletedBotId else { return }
            router.botsPath.removeAll { route in
                if case .botThread(let id, _, _) = route {
                    return id == deletedBotId
                }
                return false
            }
            stores.bots.send(.clearDeletedBotNotice)
        }
        .modifier(
            CreateRoomSheetModifier(
                router: router,
                stores: stores,
                isPresented: $createRoomPresented,
                awaitingNavigation: $awaitingCreatedRoomNavigation
            )
        )
    }

    private struct CreateRoomSheetModifier: ViewModifier {
        let router: AppRouter
        let stores: AppStores
        @Binding var isPresented: Bool
        @Binding var awaitingNavigation: Bool

        func body(content: Content) -> some View {
            content
                .sheet(
                    isPresented: $isPresented,
                    onDismiss: {
                        awaitingNavigation = false
                        router.sheetCoordinator.dismissSheet(id: "drawer-create-room")
                    }
                ) {
                    CreateRoomSheetView(
                        bots: stores.bots.state.bots,
                        isCreating: stores.bots.state.isCreatingRoom,
                        errorMessage: stores.bots.state.roomActionError,
                        estopActive: stores.halt.state.estop.active
                    ) { roomName, mode, botIds, starterPrompt in
                        awaitingNavigation = true
                        stores.bots.send(
                            .createRoom(
                                name: roomName,
                                mode: mode,
                                botIds: botIds,
                                maxHops: nil,
                                coordinatorBotId: botIds.first,
                                starterPrompt: starterPrompt
                            )
                        )
                    }
                    .onDisappear { router.sheetCoordinator.dismissSheet(id: "drawer-create-room") }
                }
                .onChange(of: stores.bots.state.roomActionError) { _, error in
                    guard awaitingNavigation, error != nil else { return }
                    awaitingNavigation = false
                }
                .onChange(of: stores.bots.state.lastCreatedRoom) { _, created in
                    guard awaitingNavigation, let created else { return }
                    awaitingNavigation = false
                    isPresented = false
                    stores.bots.send(.clearRoomCreationNotice)
                    router.selectedTab = .bots
                    router.botsPath.append(.roomDetail(roomId: created.id, roomName: created.name))
                }
        }
    }

    @ViewBuilder
    private func tabContent(layout: AgentFlowTabLayout, visibility: RootShellVisibility) -> some View {
        switch router.selectedTab {
        case .home:
            NavigationStack(path: $router.homePath) {
                BriefingView(
                    board: stores.board,
                    orchestrator: stores.orchestrator,
                    bots: stores.bots,
                    hostMode: stores.hostMode.state.status?.mode,
                    connection: stores.connection,
                    projects: stores.projects,
                    modelRepository: stores.composerModelRepository,
                    appUpdates: stores.appUpdates,
                    unreadCount: stores.notifications.state.unreadCount,
                    qaPendingCount: stores.qa.state.awaitingApprovalCount,
                    estopActive: stores.halt.state.estop.active,
                    hasShellConnectionBanner: stores.connection.state.requiresRepair || isHostLinkLineVisible,
                    onOpenCard: open,
                    onOpenConfirmations: { router.selectedTab = .confirmations },
                    onOpenProjects: openProjects,
                    onOpenWork: { projectId in
                        router.push(.projectDiff(projectId: projectId))
                    },
                    onOpenWorkflow: { router.push(.workflowSettings) },
                    onOpenConnections: { router.push(.connectionSettings) },
                    onOpenDiagnostics: { router.push(.healthStudio) },
                    onOpenProjectSession: openProjectSession,
                    onOpenQa: { router.push(.qaList) },
                    onOpenNotifications: { router.push(.notifications) },
                    onOpenHalt: { router.push(.halt) },
                    onOpenSettings: { router.push(.settings) },
                    onOpenDeviceSettings: { router.push(.deviceSettings) },
                    onNewSession: { project in
                        router.push(.newProjectSession(projectId: project.id, projectName: project.name))
                    },
                    onOpenBots: openBots,
                    onOpenSchedules: {
                        router.pendingScheduleRoutineId = nil
                        router.push(.schedules)
                    },
                    onOpenUsage: { router.isUsagePresented = true },
                    onOpenAppUpdates: { router.push(.appUpdates) },
                    onPair: { router.isPairingPresented = true },
                    onOpenBot: { bot in
                        stores.bots.send(.selectBot(bot.id))
                        router.selectedTab = .bots
                        router.botsPath.append(.botThread(botId: bot.id, botName: bot.displayName, runId: bot.activeRunId))
                    },
                    onCreateBot: { router.push(.botCatalog) },
                    onCreateGroup: openCreateRoom
                )
                .navigationDestination(for: AppRoute.self, destination: destination)
            }
        case .confirmations:
            NavigationStack(path: $router.confirmationsPath) {
                BoardView(
                    board: stores.board,
                    bots: stores.bots,
                    connection: stores.connection,
                    unreadCount: stores.notifications.state.unreadCount,
                    estopActive: stores.halt.state.estop.active,
                    hasShellConnectionBanner: stores.connection.state.requiresRepair || isHostLinkLineVisible,
                    onOpenCard: open,
                    onOpenNotifications: { router.push(.notifications) },
                    onOpenHalt: { router.push(.halt) },
                    onOpenSettings: { router.push(.settings) },
                    onPair: { router.isPairingPresented = true },
                    onOpenDrawer: { confirmationsDrawerPresented = true }
                )
                .modifier(WorkspaceDrawer(
                    quickAccessPresented: $confirmationsDrawerPresented,
                    searching: $confirmationsDrawerSearch,
                    onTarget: { project in
                        guard stores.projects.state.projects.contains(where: { $0.id == project.id }) else { return }
                        router.projectDetailId = project.id
                        stores.projects.send(.selectProject(project.id))
                        router.selectedTab = .projects
                    },
                    orchestrator: stores.orchestrator,
                    usesHomeTarget: false,
                    connection: stores.connection,
                    projects: stores.projects,
                    appUpdates: stores.appUpdates,
                    unreadCount: stores.notifications.state.unreadCount,
                    qaPendingCount: stores.qa.state.awaitingApprovalCount,
                    estopActive: stores.halt.state.estop.active,
                    onOpenConfirmations: { router.selectedTab = .confirmations },
                    onOpenProjects: openProjects,
                    onOpenWork: { projectId in
                        router.push(.projectDiff(projectId: projectId))
                    },
                    onOpenWorkflow: { router.push(.workflowSettings) },
                    onOpenConnections: { router.push(.connectionSettings) },
                    onOpenDiagnostics: { router.push(.healthStudio) },
                    onOpenProjectSession: openProjectSession,
                    onOpenQa: { router.push(.qaList) },
                    onOpenNotifications: { router.push(.notifications) },
                    onOpenHalt: { router.push(.halt) },
                    onOpenSettings: { router.push(.settings) },
                    onNewSession: { project in
                        router.push(.newProjectSession(projectId: project.id, projectName: project.name))
                    },
                    onOpenBots: openBots,
                    onOpenSchedules: {
                        router.pendingScheduleRoutineId = nil
                        router.push(.schedules)
                    },
                    onOpenUsage: { router.isUsagePresented = true },
                    onOpenAppUpdates: { router.push(.appUpdates) },
                    onPair: { router.isPairingPresented = true },
                    bots: stores.bots.state.bots,
                    confirmationsCount: stores.board.state.titleCount,
                    isOnline: isHostReachableOnline,
                    hasHostCliUpdate: hostCliUpdateAvailable,
                    onOpenBot: { bot in
                        stores.bots.send(.selectBot(bot.id))
                        router.selectedTab = .bots
                        router.botsPath.append(.botThread(botId: bot.id, botName: bot.displayName, runId: bot.activeRunId))
                    },
                    onCreateBot: { router.push(.botCatalog) },
                    onCreateGroup: openCreateRoom
                ))
                .navigationDestination(for: AppRoute.self, destination: destination)
            }
        case .projects:
            NavigationStack(path: $router.projectsPath) {
                projectsView(selection: $router.projectDetailId, work: false, layout: layout)
                    .modifier(WorkspaceDrawer(
                        quickAccessPresented: $projectDrawerPresented,
                        searching: $projectDrawerSearch,
                        onTarget: { project in
                            guard stores.projects.state.projects.contains(where: { $0.id == project.id }) else { return }
                            router.projectDetailId = project.id
                            stores.projects.send(.selectProject(project.id))
                        },
                        orchestrator: stores.orchestrator,
                        usesHomeTarget: false,
                        connection: stores.connection,
                        projects: stores.projects,
                        appUpdates: stores.appUpdates,
                        unreadCount: stores.notifications.state.unreadCount,
                        qaPendingCount: stores.qa.state.awaitingApprovalCount,
                        estopActive: stores.halt.state.estop.active,
                        onOpenConfirmations: { router.selectedTab = .confirmations },
                        onOpenProjects: openProjects,
                        onOpenWork: { projectId in
                            router.push(.projectDiff(projectId: projectId))
                        },
                        onOpenWorkflow: { router.push(.workflowSettings) },
                        onOpenConnections: { router.push(.connectionSettings) },
                        onOpenDiagnostics: { router.push(.healthStudio) },
                        onOpenProjectSession: openProjectSession,
                        onOpenQa: { router.push(.qaList) },
                        onOpenNotifications: { router.push(.notifications) },
                        onOpenHalt: { router.push(.halt) },
                        onOpenSettings: { router.push(.settings) },
                        onNewSession: { project in
                            router.push(.newProjectSession(projectId: project.id, projectName: project.name))
                        },
                        onOpenBots: openBots,
                        onOpenSchedules: {
                        router.pendingScheduleRoutineId = nil
                        router.push(.schedules)
                    },
                        onOpenUsage: { router.isUsagePresented = true },
                        onOpenAppUpdates: { router.push(.appUpdates) },
                        onPair: { router.isPairingPresented = true },
                        bots: stores.bots.state.bots,
                        confirmationsCount: stores.board.state.titleCount,
                        isOnline: isHostReachableOnline,
                        hasHostCliUpdate: hostCliUpdateAvailable,
                        onOpenBot: { bot in
                            stores.bots.send(.selectBot(bot.id))
                            router.selectedTab = .bots
                            router.botsPath.append(.botThread(botId: bot.id, botName: bot.displayName, runId: bot.activeRunId))
                        },
                        onCreateBot: { router.push(.botCatalog) },
                        onCreateGroup: openCreateRoom
                    ))
                    .navigationDestination(for: AppRoute.self, destination: destination)
            }
        case .bots:
            botStack(visibility: visibility)
        }
    }

    private func adaptiveControlStrip(tier: NaraLayoutTier, rightPanelOpen: Bool, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            if tier == .narrow {
                Button {
                    layoutState.toggleLeftDrawer()
                } label: {
                    Image(systemName: "sidebar.left")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                        .foregroundStyle(layoutState.isLeftDrawerOpen ? palette.fg : palette.fg2)
                        .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("대화 목록")
                .accessibilityIdentifier("nara-shell-sidebar-toggle")
            }
            Spacer(minLength: 0)
            Button {
                layoutState.toggleOverview()
            } label: {
                Image(systemName: "sidebar.right")
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                    .foregroundStyle(rightPanelOpen ? palette.fg : palette.fg2)
                    .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("오른쪽 목록")
            .accessibilityIdentifier("nara-shell-panel-toggle")
        }
        .padding(.horizontal, AgentFlowSpace.u2)
        .frame(minHeight: AgentFlowComponentSize.controlMd)
        .background(palette.bg)
    }

    private func adaptiveSidebar(presentation: HomeQuickAccessSheet.Presentation) -> some View {
        HomeQuickAccessSheet(
            items: HomeQuickAccessItem.items(
                unreadCount: stores.notifications.state.unreadCount,
                qaPendingCount: stores.qa.state.awaitingApprovalCount,
                estopActive: stores.halt.state.estop.active,
                activeHostLabel: stores.connection.state.activeProfile?.label
            ),
            activeHostLabel: stores.connection.state.activeProfile?.label,
            onSelect: { action in
                layoutState.setLeftDrawerOpen(false)
                handleAdaptiveQuickAccess(action)
            },
            onClose: {
                layoutState.setLeftDrawerOpen(false)
            },
            projects: stores.projects.state.projects,
            projectlessSessions: stores.projects.state.projectlessSessions,
            onTarget: { project in
                layoutState.setLeftDrawerOpen(false)
                router.projectDetailId = project.id
                stores.projects.send(.selectProject(project.id))
                router.selectedTab = .projects
            },
            onOpenSession: { session, project in
                let resolved = project ?? ProjectSessionProjection.projectlessPlaceholder(for: session)
                layoutState.setLeftDrawerOpen(false)
                openProjectSession(resolved.id, resolved.name, session.id)
            },
            onTogglePin: { session in
                sidebarPinErrorMessage = nil
                ConversationPinActions.toggle(
                    session: session,
                    projects: stores.projects,
                    connection: stores.connection,
                    onError: { sidebarPinErrorMessage = $0 }
                )
            },
            canEditWorkspace: stores.connection.state.canEditWorkspace && isHostReachableOnline,
            pinErrorMessage: sidebarPinErrorMessage,
            onDismissPinError: { sidebarPinErrorMessage = nil },
            installedVersion: stores.appUpdates.state.installed.version,
            availableUpdateVersion: isHostReachableOnline && !(presentation == .rail && router.isViewingSettingsOrUpdates) && stores.appUpdates.state.showsHomeNotice
                ? stores.appUpdates.state.availableSnapshot?.latestVersion
                : nil,
            hasUpdateNotice: isHostReachableOnline && !(presentation == .rail && router.isViewingSettingsOrUpdates) && stores.appUpdates.state.alertsEnabled && (stores.appUpdates.state.showsHomeNotice || hostCliUpdateAvailable),
            hasCliUpdateNotice: isHostReachableOnline && !(presentation == .rail && router.isViewingSettingsOrUpdates) && stores.appUpdates.state.alertsEnabled && hostCliUpdateAvailable,
            onOpenAppUpdates: {
                layoutState.setLeftDrawerOpen(false)
                router.push(.appUpdates)
            },
            selectedAccount: stores.orchestrator.state.selectedModel?.isDefaultReset == true ? nil : stores.orchestrator.state.selectedModel?.accountId,
            workspaceAvailable: stores.connection.state.activeProfile != nil,
            presentation: presentation,
            bots: stores.bots.state.bots,
            unreadCount: stores.notifications.state.unreadCount,
            confirmationsCount: stores.board.state.titleCount,
            estopActive: stores.halt.state.estop.active,
            onOpenBot: { bot in
                layoutState.setLeftDrawerOpen(false)
                stores.bots.send(.selectBot(bot.id))
                router.selectedTab = .bots
                router.botsPath.append(.botThread(botId: bot.id, botName: bot.displayName, runId: bot.activeRunId))
            },
            onCreateBot: {
                layoutState.setLeftDrawerOpen(false)
                router.push(.botCatalog)
            },
            onCreateGroup: {
                layoutState.setLeftDrawerOpen(false)
                openCreateRoom()
            },
            onAddProject: stores.connection.state.canEditWorkspace && isHostReachableOnline ? {
                layoutState.setLeftDrawerOpen(false)
                guard stores.connection.state.canEditWorkspace, isHostReachableOnline else { return }
                if router.sheetCoordinator.presentSheet(id: "sidebar-project-addProject") {
                    sidebarChoosingFor = .addProject
                }
            } : nil
        )
    }

    private func openCreateRoom() {
        if router.sheetCoordinator.presentSheet(id: "drawer-create-room") {
            createRoomPresented = true
        }
    }

    private func handleAdaptiveQuickAccess(_ action: HomeQuickAccessAction) {
        switch action {
        case .recent:
            guard stores.connection.state.activeProfile != nil else {
                router.isPairingPresented = true
                return
            }
            if router.sheetCoordinator.presentSheet(id: "sidebar-recent") {
                sidebarShowingRecent = true
            }
        case .projects:
            openProjects()
        case .workflow:
            router.push(.workflowSettings)
        case .connections:
            router.push(.connectionSettings)
        case .diagnostics:
            router.push(.healthStudio)
        case .changes, .compose, .newTask:
            guard stores.connection.state.activeProfile != nil else {
                router.isPairingPresented = true
                return
            }
            let intent: SidebarProjectAction = action == .changes ? .work : .newSession
            if router.selectedTab == .home,
               let project = stores.projects.state.projects.first(where: { $0.id == stores.orchestrator.state.selectedProjectId }) {
                switch intent {
                case .work:
                    if project.isGeneralProject {
                        router.generalRedirectNotice = ProjectPage.generalTabRedirectMessage
                        router.selectedTab = .projects
                        router.projectDetailId = project.id
                    } else {
                        router.push(.projectDiff(projectId: project.id))
                    }
                case .newSession: router.push(.newProjectSession(projectId: project.id, projectName: project.name))
                case .addProject:
                    router.projectDetailId = project.id
                    stores.projects.send(.selectProject(project.id))
                    router.selectedTab = .projects
                }
            } else if router.sheetCoordinator.presentSheet(id: "sidebar-project-\(intent)") {
                sidebarChoosingFor = intent
            }
        case .search:
            guard stores.connection.state.activeProfile != nil else {
                router.isPairingPresented = true
                return
            }
            if router.sheetCoordinator.presentSheet(id: "sidebar-search") {
                sidebarSearching = true
            }
        case .bots:
            openBots()
        case .approvals:
            router.selectedTab = .confirmations
        case .schedules:
            router.pendingScheduleRoutineId = nil
            router.push(.schedules)
        case .usage:
            router.isUsagePresented = true
        case .qa:
            router.push(.qaList)
        case .notifications:
            router.push(.notifications)
        case .halt:
            router.push(.halt)
        case .settings:
            router.push(.settings)
        case .pair:
            router.isPairingPresented = true
        }
    }

    private func adaptiveRightPanelContent(
        panelId: String,
        palette: AgentFlowPalette,
        showCloseButton: Bool = false
    ) -> some View {
        let activeSession = activeSessionContext
        let currentProjectId = activeSession?.projectId ?? router.projectDetailId ?? stores.orchestrator.state.selectedProjectId
        let matchedProject = currentProjectId.flatMap { id in
            id.isEmpty ? nil : stores.projects.state.projects.first { $0.id == id }
        }
        let matchedSession = activeSession.flatMap { ctx in
            matchedProject?.sessions.first { $0.id == ctx.sessionId }
                ?? stores.projects.state.projectlessSessions.first { $0.id == ctx.sessionId }
        }
        return OverviewRightPanelView(
            title: panelId == "overview" ? "스레드" : panelId,
            model: overviewModel,
            stores: stores,
            activeSession: activeSession,
            matchedSession: matchedSession,
            currentProjectId: currentProjectId,
            onClosePanel: { layoutState.closeRightPanel() },
            onOpenHostSwitcher: { openOverviewHostSwitcher() },
            onOpenProjectDiff: { projectId in
                layoutState.closeRightPanel()
                router.push(.projectDiff(projectId: projectId))
            },
            onOpenAgentTarget: { target in
                handleOverviewAgentTarget(target, activeSession: activeSession)
            },
            showCloseButton: showCloseButton
        )
    }

    private func handleOverviewAgentTarget(
        _ target: SessionAgentTarget,
        activeSession: (projectId: String, projectName: String, sessionId: String, title: String)?
    ) {
        guard target.isNavigable else { return }
        layoutState.closeRightPanel()
        func navigateToSession(_ targetSessionId: String) {
            guard targetSessionId != activeSession?.sessionId else { return }
            let matchedProject = stores.projects.state.projects.first { project in
                project.sessions.contains(where: { $0.id == targetSessionId })
            }
            openProjectSession(
                matchedProject?.id ?? activeSession?.projectId ?? "",
                matchedProject?.name ?? activeSession?.projectName ?? "",
                targetSessionId
            )
        }
        switch target {
        case .run, .unknown:
            return
        case .session(let targetSessionId):
            navigateToSession(targetSessionId)
        case .task(let targetSessionId, _):
            pendingAgentTargetNonce &+= 1
            pendingAgentTarget = (target: target, nonce: pendingAgentTargetNonce)
            navigateToSession(targetSessionId)
        case .teammate(let targetSessionId, _, _, _):
            pendingAgentTargetNonce &+= 1
            pendingAgentTarget = (target: target, nonce: pendingAgentTargetNonce)
            navigateToSession(targetSessionId)
        }
    }

    private func openOverviewHostSwitcher() {
        guard router.sheetCoordinator.presentSheet(id: OverviewHostSwitcherSheet.sheetId) else { return }
        overviewHostSwitcherPresented = true
    }

    private func closeOverviewHostSwitcher() {
        overviewHostSwitcherPresented = false
        router.sheetCoordinator.dismissSheet(id: OverviewHostSwitcherSheet.sheetId)
    }

    private func materialAccess(
        onAttach: @escaping (AttachedMaterialDraft) -> Void
    ) -> ComposerMaterialAccess {
        ComposerMaterialAccess(
            projects: stores.projects,
            connection: stores.connection.state,
            estopActive: stores.halt.state.estop.active,
            onAttach: onAttach
        )
    }

    private func openPendingAppLink() {
        router.openPendingAppLink(
            connection: stores.connection.state,
            bots: stores.bots.state.bots,
            projects: stores.projects.state.projects
        )
    }

    @ViewBuilder
    private var topShellBanner: some View {
        if hasTopShellBanner {
            VStack(spacing: 0) {
                if stores.connection.state.requiresRepair {
                    NaraNote(
                        message: NaraCopy.connectionExpired,
                        tone: .failed,
                        actionTitle: NaraCopy.reconnect,
                        actionIdentifier: "connection-expired-reconnect",
                        onAction: { router.isPairingPresented = true }
                    )
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .padding(.top, router.isShowingSettings ? AgentFlowSpace.u1 : AgentFlowSpace.u1_5)
                    .padding(.bottom, router.isShowingSettings ? 0 : AgentFlowSpace.u1_5)
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("connection-expired-note")
                } else if isHostLinkLineVisible {
                    HostLinkLine(
                        hostName: hostLinkName,
                        phase: stores.hostLink.phase,
                        lastConfirmedAt: stores.hostLink.state.lastConfirmedAt,
                        onRetry: retryHostLink
                    )
                }
                HostModeBannerView(
                    state: stores.hostMode.state,
                    onResume: { stores.hostMode.send(.resume) },
                    onOpenDetail: { router.push(.hostModeResume) }
                )
                if let generalRedirectNotice = router.generalRedirectNotice {
                    NaraNote(
                        message: generalRedirectNotice,
                        tone: .neutral,
                        actionTitle: NaraCopy.closeAction,
                        onAction: { router.generalRedirectNotice = nil }
                    )
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .padding(.vertical, AgentFlowSpace.u1_5)
                    .accessibilityIdentifier("general-project-redirect-banner")
                }
            }
        }
        AccountFailoverToastHost(store: stores.accountFailover) {
            router.push(.settings)
        }
        HostResourcesSheetHostView(
            store: stores.hostResources,
            currentProjectId: currentHostProjectId,
            hostIdentity: HostIdentityLine.text(
                profile: stores.connection.state.activeProfile,
                hostName: stores.hostResources.state.hostResources?.hostName
            ),
            onSwitchHost: { openOverviewHostSwitcher() }
        )
        .sheet(
            isPresented: $overviewHostSwitcherPresented,
            onDismiss: {
                router.sheetCoordinator.dismissSheet(id: OverviewHostSwitcherSheet.sheetId)
                if pendingOpenPairingFromHostSwitcher {
                    pendingOpenPairingFromHostSwitcher = false
                    router.isPairingPresented = true
                }
            }
        ) {
            OverviewHostSwitcherSheet(
                connection: stores.connection,
                onPair: {
                    pendingOpenPairingFromHostSwitcher = true
                    closeOverviewHostSwitcher()
                },
                onClose: {
                    pendingOpenPairingFromHostSwitcher = false
                    closeOverviewHostSwitcher()
                }
            )
        }
    }

    private var currentHostProjectId: String? {
        HostResourcesScopeResolver.currentProjectId(
            selectedTab: router.selectedTab,
            homePath: router.homePath,
            confirmationsPath: router.confirmationsPath,
            projectsPath: router.projectsPath,
            botsPath: router.botsPath,
            projectDetailId: router.projectDetailId
        )
    }

    private var hostLinkName: String {
        [stores.hostResources.state.hostResources?.hostName, stores.connection.state.activeProfile?.label]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first { !$0.isEmpty } ?? "컴퓨터"
    }

    private var hasTopShellBanner: Bool {
        stores.connection.state.requiresRepair
            || isHostLinkLineVisible
            || stores.hostMode.state.showsBootHoldBanner
            || stores.hostMode.state.showsQuarantineNotice
            || stores.hostMode.state.showsRemoteAlive
            || router.generalRedirectNotice != nil
    }

    private func open(_ card: BoardCard) {
        switch card.origin {
        case .approval(let approvalId):
            router.push(.approval(approvalId: approvalId))
        case .afRun:
            router.push(.runEvidence(cardId: card.id))
        }
    }

    @ViewBuilder
    private func destination(_ route: AppRoute) -> some View {
        switch route {
        case .approval(let id):
            ApprovalDetailView(
                approvalId: id,
                inbox: stores.inbox,
                bots: stores.bots,
                sessionScope: stores.connection.state.activeProfile?.scope,
                estopActive: stores.halt.state.estop.active,
                hostMode: stores.hostMode.state.status?.mode,
                onOpenApproval: { router.push(.approval(approvalId: $0)) }
            )
        case .runEvidence(let cardId):
            if let card = stores.board.state.cards.first(where: { $0.id == cardId }) {
                EvidenceDetailView(
                    evidence: stores.evidence,
                    card: card,
                    authenticate: { await stores.authenticate(reason: "\(card.title) 변경 내용과 검증 결과를 엽니다") },
                    loadImage: { try await stores.loadEvidenceImage($0) },
                    runActionsBlocked: RunActionGate.blockedReason(scope: stores.connection.state.activeProfile?.scope)
                )
            } else {
                EmptyStateCard(title: "작업을 찾을 수 없습니다", detail: "목록에서 사라진 작업입니다.")
            }
        case .projectWork(let projectId):
            projectsView(
                selection: Binding(
                    get: { projectId },
                    set: { router.changeWorkProject(from: projectId, to: $0) }
                ),
                work: true
            )
        case .projectDiff(let projectId):
            if let project = stores.projects.state.projects.first(where: { $0.id == projectId }) {
                if project.isGeneralProject {
                    GeneralProjectRedirectWorkspace(
                        project: project,
                        store: stores.projects,
                        connection: stores.connection,
                        open: { session, targetProject in
                            router.push(
                                .projectSession(
                                    projectId: targetProject.id,
                                    sessionId: session.id,
                                    projectName: targetProject.name,
                                    initialTitle: session.title
                                )
                            )
                        },
                        onNewSession: { targetProject in
                            router.push(.newProjectSession(projectId: targetProject.id, projectName: targetProject.name))
                        }
                    )
                    .screenBackground(AgentFlowPalette.resolved(for: colorScheme))
                } else {
                    ProjectSessionInspector(
                        project: project,
                        connection: stores.connection,
                        projectsStore: stores.projects
                    )
                }
            } else {
                EmptyStateCard(title: "프로젝트를 찾을 수 없어요", detail: "목록에서 사라진 프로젝트예요.")
            }
        case .projectPermission(let targetProjectId):
            if let project = stores.projects.state.projects.first(where: { $0.id == targetProjectId }) {
                ProjectPermissionSettingsView(
                    project: project,
                    store: stores.projects,
                    connection: stores.connection,
                    open: { session, targetProject in
                        router.push(
                            .projectSession(
                                projectId: targetProject.id,
                                sessionId: session.id,
                                projectName: targetProject.name,
                                initialTitle: session.title
                            )
                        )
                    },
                    onNewSession: { targetProject in
                        router.push(.newProjectSession(projectId: targetProject.id, projectName: targetProject.name))
                    }
                )
                .screenBackground(AgentFlowPalette.resolved(for: colorScheme))
            } else {
                EmptyStateCard(title: "프로젝트를 찾을 수 없어요", detail: "목록에서 사라진 프로젝트예요.")
            }
        case .projectSession(let projectId, let sessionId, let projectName, let initialTitle):
            let cached = stores.projects.state.projects
                .filter { projectId.isEmpty || $0.id == projectId }
                .flatMap(\.sessions)
                .first { $0.id == sessionId }
                ?? stores.projects.state.projectlessSessions.first { $0.id == sessionId }
            ProjectSessionView(
                sessionId: sessionId,
                projectName: projectName,
                initialTitle: initialTitle,
                store: stores.projectSession,
                modelRepository: stores.composerModelRepository,
                realtimeClient: stores.roomRealtimeClient,
                cachedSession: cached,
                sessionScope: stores.connection.state.activeProfile?.scope,
                estopActive: stores.halt.state.estop.active,
                hostMode: stores.hostMode.state.status?.mode,
                hostId: stores.connection.state.activeProfile?.id,
                projectId: projectId.isEmpty ? nil : projectId,
                workItemsAuthContextKey: "\(stores.connection.state.activeProfile?.id ?? "offline"):\(stores.connection.state.pairedGeneration):\(stores.connection.state.activeProfile?.scope.rawValue ?? "none"):\(stores.connection.state.shouldPollInForeground ? "1" : "0")",
                workItemsSheetScopeKey: "\(projectId)|\(sessionId)|\(stores.connection.state.activeProfile?.id ?? "offline")|\(stores.connection.state.pairedGeneration)",
                workItemsIsExpired: stores.connection.state.requiresRepair,
                workItemsRepository: stores.connection.state.workspace?.workItemsRepository(),
                swarmBatchRepository: stores.connection.state.workspace?.swarmBatchRepository(),
                pmWorkTasksRepository: stores.connection.state.workspace?.pmWorkTasksRepository(),
                inboxRepository: stores.inboxRepo,
                projectsStore: stores.projects,
                connectionStore: stores.connection,
                recallClient: stores.connection.state.workspace?.conversationRecallClient(),
                projectRepository: stores.projectRepo,
                onOpenSideChat: { created in
                    openProjectSession(
                        created.projectId.isEmpty ? projectId : created.projectId,
                        projectName,
                        created.id
                    )
                },
                onOpenWorkTaskSession: { targetProjectId, targetSessionId, targetTitle, parentPmId in
                    router.openWorkTaskSession(
                        projectId: targetProjectId.isEmpty ? projectId : targetProjectId,
                        projectName: projectName,
                        sessionId: targetSessionId,
                        title: targetTitle,
                        parentSessionId: parentPmId
                    )
                },
                onReturnToParentPm: { targetProjectId, parentPmId, resolvedProjectName in
                    let resolvedProject = targetProjectId.isEmpty ? projectId : targetProjectId
                    let parentTitle = stores.projects.state.projects
                        .filter { resolvedProject.isEmpty || $0.id == resolvedProject }
                        .flatMap(\.sessions)
                        .first { $0.id == parentPmId }?.title
                        ?? "\(resolvedProjectName) PM"
                    router.returnToParentPm(
                        projectId: resolvedProject,
                        projectName: resolvedProjectName,
                        parentSessionId: parentPmId,
                        parentTitle: parentTitle
                    )
                },
                onInsertIntoParentMainChat: { parentId, reply in
                    let existingDraft = stores.projectSession.state.draftsBySessionId[parentId]
                    let merged = SideChatComposerInsertPolicy.appendReply(reply, into: existingDraft?.text ?? "")
                    stores.projectSession.send(
                        .adoptDraft(
                            sessionId: parentId,
                            draft: ComposerDraftSnapshot(
                                text: merged,
                                attachments: existingDraft?.attachments ?? [],
                                attachedMaterial: existingDraft?.attachedMaterial
                            )
                        )
                    )
                    openProjectSession(projectId, projectName, parentId)
                },
                onOpenProjectDiff: { targetProjectId in
                    router.push(.projectDiff(projectId: targetProjectId))
                },
                onUnblockWorkTask: { target, targetProjectId in
                    switch target {
                    case .inbox:
                        router.confirmationsPath.removeAll()
                        router.selectedTab = .confirmations
                    case .projectPermission:
                        let resolvedProject = (targetProjectId?.isEmpty == false) ? targetProjectId! : projectId
                        if !resolvedProject.isEmpty {
                            router.push(.projectPermission(projectId: resolvedProject))
                        } else {
                            router.projectsPath.removeAll()
                            router.selectedTab = .projects
                        }
                    case .permissionLimits:
                        router.push(.permissionSettings)
                    case .unknown:
                        break
                    }
                },
                onOpenHostSwitcher: {
                    openOverviewHostSwitcher()
                },
                hostResourcesStore: stores.hostResources,
                hasPendingApproval: stores.inbox.state.approvals.contains { $0.source == .sessionTool && $0.botId == sessionId },
                liveSurfaceClient: stores.connection.state.workspace?.liveSurfaceClient(),
                secretRequestRepository: stores.connection.state.workspace?.secretRequestClient(),
                pendingAgentTarget: pendingAgentTarget,
                onConsumePendingAgentTarget: {
                    pendingAgentTarget = nil
                },
                onOpenAgentSession: { targetSessionId in
                    let matchedProject = stores.projects.state.projects.first { project in
                        project.sessions.contains(where: { $0.id == targetSessionId })
                    }
                    openProjectSession(
                        matchedProject?.id ?? projectId,
                        matchedProject?.name ?? projectName,
                        targetSessionId
                    )
                }
            )
            .followingMovedSession { movedId in
                stores.projects.send(.load)
                router.follow(
                    from: route,
                    to: .projectSession(
                        projectId: projectId, sessionId: movedId,
                        projectName: projectName, initialTitle: initialTitle
                    )
                )
            }
        case .newProjectSession(let projectId, let projectName):
            NewProjectSessionView(
                projectId: projectId,
                projectName: projectName,
                connection: stores.connection,
                projectsStore: stores.projects,
                estopActive: stores.halt.state.estop.active,
                hostMode: stores.hostMode.state.status?.mode,
                recallClient: stores.connection.state.workspace?.conversationRecallClient(),
                selectedNewChatAccounts: stores.connection.state.canEditWorkspace && stores.accountFailover.state.settingsSlice.allowConversationAccountSwitch
                    ? stores.accountFailover.state.settingsSlice.selectedNewChatAccounts
                    : [:],
                onManageMemories: { router.push(.settings) },
                onCreatedSession: { created in
                    router.recordLastProjectSession(
                        hostId: stores.connection.state.activeProfile?.id,
                        projectId: projectId,
                        sessionId: created.id
                    )
                    stores.projects.send(.load)
                    router.replace(
                        .newProjectSession(projectId: projectId, projectName: projectName),
                        with: .projectSession(
                            projectId: projectId,
                            sessionId: created.id,
                            projectName: projectName,
                            initialTitle: created.title
                        )
                    )
                },
                onOpenExistingSession: { existingProjectId, existingProjectName, sessionId, fallbackTitle in
                    let project = stores.projects.state.projects.first { $0.id == existingProjectId }
                    let session = project?.sessions.first { $0.id == sessionId }
                    router.push(
                        .projectSession(
                            projectId: existingProjectId,
                            sessionId: sessionId,
                            projectName: existingProjectName,
                            initialTitle: session?.title ?? fallbackTitle ?? existingProjectName
                        )
                    )
                }
            )
        case .botThread(let botId, let botName, let runId):
            let sessionScope = stores.connection.state.activeProfile?.scope
            let bot = stores.bots.state.bots.first { $0.id == botId }
            let currentRunId = bot?.activeRunId ?? stores.bots.state.queuedRunIds[botId] ?? runId
            let qaRequests = stores.qa.state.requests(forBotId: botId, runId: currentRunId)
            let canToggleMcp = sessionScope == .standard
            BotLiveRunView(
                botId: botId,
                botName: bot?.displayName ?? botName,
                runId: currentRunId,
                modelRepository: stores.composerModelRepository,
                currentModel: stores.bots.state.botModels[botId],
                sending: stores.bots.state.sendingPromptBotIds.contains(botId),
                sentCount: stores.bots.state.sentPromptCounts[botId] ?? 0,
                initialDraft: stores.bots.state.handoffDraftsByBotId[botId],
                onConsumeInitialDraft: {
                    stores.bots.send(.consumeHandoffDraft(botId: botId))
                },
                storedDraft: stores.bots.state.draftsByBotId[botId] ?? .empty,
                onUpdateDraft: { updated in
                    stores.bots.send(.updateBotDraft(botId: botId, draft: updated))
                },
                botSummary: bot,
                activeConversationId: stores.bots.state.chatConversationIdByBotId[botId],
                chatMessages: stores.bots.state.chatMessagesByBotId[botId] ?? [],
                chatLoads: stores.bots.state.chatLoadsByBotId[botId] ?? 0,
                chatMessagesError: stores.bots.state.chatMessagesErrorByBotId[botId],
                isFetchingChatMessages: stores.bots.state.fetchingChatBotIds.contains(botId),
                checkActiveChatMessageIds: {
                    BotChatPollPolicy.activeMessageIds(
                        in: stores.bots.state.chatMessagesByBotId[botId] ?? []
                    )
                },
                checkIsFetchingChatMessages: {
                    stores.bots.state.fetchingChatBotIds.contains(botId)
                },
                deliverables: stores.bots.state.deliverables,
                hasPendingApproval: stores.inbox.state.approvals.contains { $0.botId == botId },
                promptError: stores.bots.state.promptErrors[botId],
                acceptedSubmissions: stores.bots.state.acceptedSubmissions,
                failedSubmissions: stores.bots.state.failedSubmissions,
                pendingSubmissions: stores.bots.state.pendingSubmissions,
                resultChecklistsByKey: stores.bots.state.resultChecklistsByKey,
                checklistBusyKeys: stores.bots.state.checklistBusyKeys,
                checklistErrorsByKey: stores.bots.state.checklistErrorsByKey,
                botsResultChecklistsSupported: stores.projects.state.serverCapabilities.supportsBotsResultChecklists,
                attachedMaterial: stores.bots.state.attachedMaterialByBotId[botId],
                materialSendRefusal: stores.bots.state.materialRefusalByBotId[botId],
                onClearAttachedMaterial: {
                    stores.bots.send(.clearAttachedMaterial(botId: botId))
                },
                materialAccess: materialAccess {
                    stores.bots.send(.attachMaterial(botId: botId, material: $0))
                },
                onLoadResultChecklist: { blockId in
                    guard stores.projects.state.serverCapabilities.supportsBotsResultChecklists else { return }
                    stores.bots.send(.loadResultChecklist(botId: botId, blockId: blockId))
                },
                onToggleResultChecklistItem: { blockId, itemId, checked, conversationId in
                    guard stores.projects.state.serverCapabilities.supportsBotsResultChecklists else { return }
                    stores.bots.send(
                        .toggleResultChecklistItem(
                            botId: botId,
                            blockId: blockId,
                            itemId: itemId,
                            checked: checked,
                            conversationId: conversationId
                        )
                    )
                },
                mcpInstalls: stores.bots.state.mcpInstalls,
                canToggleMcp: canToggleMcp,
                mcpBusyInstallIds: stores.bots.state.mcpBusyInstallIds,
                mcpError: stores.bots.state.mcpError,
                mcpErrorSource: stores.bots.state.mcpErrorSource,
                mcpPreviewServers: stores.bots.state.mcpPreviewByBotId[botId] ?? [],
                mcpPreviewError: stores.bots.state.mcpPreviewError,
                botIntegrations: stores.bots.state.botIntegrationsByBotId[botId] ?? [],
                botIntegrationsError: stores.bots.state.botIntegrationsError,
                botAutomations: stores.bots.state.automationsByBotId[botId] ?? [],
                automationsError: stores.bots.state.automationsError,
                resumableSessions: stores.bots.state.resumableSessions,
                resumableBusySessionIds: stores.bots.state.resumableBusySessionIds,
                resumableNotice: stores.bots.state.resumableNotice,
                resumableError: stores.bots.state.resumableError,
                sessionScope: sessionScope,
                requiresRepair: stores.connection.state.requiresRepair,
                estopActive: stores.halt.state.estop.active,
                hostMode: stores.hostMode.state.status?.mode,
                browserCapabilities: stores.bots.state.browserCapabilitiesByBotId[botId] ?? BotBrowserCapabilities(),
                browserWallRequest: stores.bots.state.browserWallRequestByBotId[botId],
                routines: stores.bots.state.routinesByBotId[botId] ?? [],
                routineBusyIds: stores.bots.state.routineBusyIds,
                routineError: stores.bots.state.routineError,
                botToggleBusy: stores.bots.state.botToggleBusyIds.contains(botId),
                botToggleError: stores.bots.state.botToggleError,
                botDeleteBusy: stores.bots.state.deletingBotIds.contains(botId),
                botDeleteError: stores.bots.state.botDeleteError,
                workflowRuns: stores.bots.state.workflowRuns,
                handoffsByRunId: stores.bots.state.handoffsByRunId,
                workflowBusyRunIds: stores.bots.state.workflowBusyRunIds,
                workflowError: stores.bots.state.workflowError,
                qaRequests: qaRequests,
                qaNodeOnline: stores.qa.state.nodeOnline,
                qaSubmitting: stores.qa.state.isSubmitting,
                qaError: stores.qa.state.errorMessage(for: qaRequests),
                onApproveQa: { stores.qa.send(.approve($0)) },
                onDiscardQa: { stores.qa.send(.discard($0)) },
                onRerunQaPlatform: { req, platform in
                    stores.qa.send(.rerun(requestId: req.requestId, platform: platform))
                },
                onOpenQaDetail: { req, platform in
                    let targetPlatform = platform ?? req.requiredPlatforms.first
                    let attempt = targetPlatform.flatMap { req.latestAttempt(for: $0)?.attempt }
                    router.push(.qaDetail(afRun: req.afRun, requestId: req.requestId, platform: targetPlatform, attempt: attempt))
                },
                onToggleMcp: { installId, enabled in
                    stores.bots.send(.toggleMcpForBot(installId: installId, botId: botId, enabled: enabled))
                },
                onToggleBotState: { nextActive in
                    guard BotLiveRunView.canMutateBotControl(
                        scope: stores.connection.state.activeProfile?.scope,
                        estopActive: stores.halt.state.estop.active,
                        requiresRepair: stores.connection.state.requiresRepair
                    ) else { return }
                    stores.bots.send(.toggleBotState(botId: botId, active: nextActive))
                },
                conversationStops: stores.bots.state.conversationStops,
                botStopGeneration: stores.bots.state.botStopGeneration,
                onObserveBotStopTarget: { target in
                    stores.bots.send(.observeBotStopTarget(target))
                },
                onStopConversation: { target in
                    stores.bots.send(.stopBotConversation(target))
                },
                onBotConversationTerminal: { event in
                    stores.bots.send(.botConversationTerminal(event))
                },
                onDeleteBot: {
                    guard MobileBotActionGate.canDeleteBot(
                        scope: stores.connection.state.activeProfile?.scope,
                        estopActive: stores.halt.state.estop.active
                    ), !stores.connection.state.requiresRepair else { return }
                    stores.bots.send(.deleteBot(botId: botId))
                },
                onToggleRoutine: { routineId, paused in
                    stores.bots.send(.toggleRoutine(botId: botId, routineId: routineId, paused: paused))
                },
                onOpenSchedules: {
                    router.pendingScheduleRoutineId = nil
                    router.push(.schedules)
                },
                onOpenScheduleDetail: { routineId in
                    router.pendingScheduleRoutineId = routineId
                    router.push(.schedules)
                },
                onCompleteHandoff: { wfRunId, handoffId, decision, reason in
                    stores.bots.send(.completeWorkflowHandoff(runId: wfRunId, handoffId: handoffId, decision: decision, reason: reason))
                },
                onLoadScreenshot: { artifactId in
                    try await stores.loadBrowserScreenshot(botId: botId, artifactId: artifactId)
                },
                onResolveBrowserWall: { action, wallRunId, wallAt in
                    stores.bots.send(.resolveBrowserWall(botId: botId, action: action, runId: wallRunId, wallAt: wallAt))
                },
                onResumeSession: { sessionId in
                    stores.bots.send(.resumeSessionRecovery(sessionId: sessionId))
                },
                onDismissResumableNotice: {
                    stores.bots.send(.dismissResumableNotice)
                },
                onLoadPreSendContext: {
                    if stores.bots.state.selectedBotId != botId {
                        stores.bots.send(.selectBot(botId))
                    }
                    stores.bots.send(.loadBotMessages(botId: botId))
                    stores.bots.send(.loadMcpPreview(projectId: stores.projects.state.selectedProjectId, botId: botId))
                    stores.bots.send(.loadBotIntegrations(botId: botId))
                    stores.bots.send(.loadBotAutomations(botId: botId))
                    stores.bots.send(.loadResumableSessions)
                },
                onRefreshMessages: {
                    stores.bots.send(.loadBotMessages(botId: botId))
                },
                hostId: stores.connection.state.activeProfile?.id,
                dashboardAuthContextKey: "\(stores.connection.state.activeProfile?.id ?? "offline"):\(stores.connection.state.pairedGeneration):\(stores.connection.state.activeProfile?.scope.rawValue ?? "none")",
                dashboardMemoryClient: stores.connection.state.workspace?.botDashboardMemoryClient(),
                recallClient: stores.connection.state.workspace?.conversationRecallClient(),
                allowedProjectIds: stores.connection.state.currentDeviceAllowedProjectIds,
                onOpenSettings: {
                    router.push(.settings)
                },
                onUnauthorized: {
                    stores.connection.send(.sessionUnauthorized)
                },
                onSendPrompt: { stores.bots.send(.sendPrompt(botId: botId, prompt: $0, model: $1, attachments: $2, deepDrill: $3)) },
                onSubmitForm: { [host = stores.connection.state.activeProfile] blockId, values in
                    guard let host else { return }
                    stores.bots.send(.submitGenUiOnHost(host: host, botId: botId, blockId: blockId, values: values))
                },
                onOpenApproval: { router.push(.approval(approvalId: $0)) },
                onOpenApprovals: {
                    router.selectedTab = .confirmations
                }
            )
            .id("\(stores.connection.state.activeProfile?.id ?? "")-\(botId)")
        case .roomDetail(let roomId, let roomName):
            RoomDetailView(
                roomId: roomId,
                initialRoomName: roomName,
                store: stores.roomDetail,
                allBots: stores.bots.state.bots,
                realtimeClient: stores.roomRealtimeClient,
                sessionScope: stores.connection.state.activeProfile?.scope,
                estopActive: stores.halt.state.estop.active,
                requiresRepair: stores.connection.state.requiresRepair,
                pairedGeneration: stores.connection.state.pairedGeneration,
                onOpenBotHandoff: { handoff in
                    let matchedBot = stores.bots.state.bots.first { $0.id == handoff.botId }
                    let resolvedName = handoff.displayName ?? matchedBot?.displayName ?? handoff.botId
                    if let prompt = handoff.prompt, !prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        stores.bots.send(.stageHandoffDraft(botId: handoff.botId, prompt: prompt))
                    }
                    stores.bots.send(.selectBot(handoff.botId))
                    router.push(.botThread(botId: handoff.botId, botName: resolvedName, runId: matchedBot?.activeRunId))
                },
                onOpenConnection: {
                    router.push(.settings)
                },
                materialAccess: materialAccess { stores.roomDetail.send(.attachMaterial($0)) }
            )
        case .botCatalog:
            BotCatalogView(
                bots: stores.bots,
                sessionScope: stores.connection.state.activeProfile?.scope,
                estopActive: stores.halt.state.estop.active,
                onDeleteBot: { botId in
                    stores.bots.send(.deleteBot(botId: botId))
                }
            )
        case .schedules:
            let profile = stores.connection.state.activeProfile
            let scheduleHostContextKey = "\(profile?.id ?? "offline"):\(profile?.baseURL.absoluteString ?? ""):\(stores.connection.state.pairedGeneration):\(profile?.scope.rawValue ?? "none")"
            SchedulesView(
                botRepo: stores.botRepo,
                bots: stores.bots.state.bots,
                sessionScope: profile?.scope,
                estopActive: stores.halt.state.estop.active,
                hostMode: stores.hostMode.state.status?.mode,
                hostContextKey: scheduleHostContextKey,
                isOnline: isHostReachableOnline,
                initialRoutineId: router.pendingScheduleRoutineId,
                onConsumeInitialRoutineId: { router.pendingScheduleRoutineId = nil },
                onOpenBot: { bot in
                    stores.bots.send(.selectBot(bot.id))
                    router.push(.botThread(botId: bot.id, botName: bot.displayName, runId: bot.activeRunId))
                }
            )
        case .healthStudio:
            HealthStudioView(
                store: stores.healthStudio,
                connection: stores.connection,
                onPair: { router.isPairingPresented = true }
            )
        case .qaList:
            QaRequestListView(
                qa: stores.qa,
                connection: stores.connection,
                onOpenRequest: { request in
                    let platform = request.requiredPlatforms.first
                    let attempt = platform.flatMap { request.latestAttempt(for: $0)?.attempt }
                    router.push(.qaDetail(afRun: request.afRun, requestId: request.requestId, platform: platform, attempt: attempt))
                },
                onPair: { router.isPairingPresented = true }
            )
        case .qaDetail(let afRun, let requestId, let platform, let attempt):
            QaResultDetailView(
                afRun: afRun,
                requestId: requestId,
                initialPlatform: platform,
                initialAttempt: attempt,
                qa: stores.qa,
                loadArtifact: { reqId, plat, att, art in
                    try await stores.loadQaArtifact(requestId: reqId, platform: plat, attempt: att, artifact: art)
                }
            )
        case .hostModeResume:
            HostModeResumeDetailView(
                hostMode: stores.hostMode,
                hostLabel: stores.connection.state.activeProfile?.label ?? "원격 호스트",
                qaNodeOnline: stores.qa.state.nodeOnline,
                pendingApprovals: stores.inbox.state.approvals,
                onOpenApproval: { router.push(.approval(approvalId: $0)) },
                onDismiss: router.dismissal(for: route)
            )
        case .notifications:
            let profile = stores.connection.state.activeProfile
            let isOffline = profile == nil
                || stores.connection.state.requiresRepair
                || (stores.connection.state.health == nil
                    && !stores.connection.state.isCheckingHealth
                    && stores.connection.state.errorMessage != nil)
            let isConnected = !isOffline
            let canMutate = BotDashboardMemoryPolicy.canMutate(
                scope: profile?.scope,
                estopActive: stores.halt.state.estop.active,
                hostMode: stores.hostMode.state.status?.mode,
                isConnected: isConnected
            )
            let blockedReason = BotDashboardMemoryPolicy.mutationDisabledReasonKo(
                scope: profile?.scope,
                estopActive: stores.halt.state.estop.active,
                hostMode: stores.hostMode.state.status?.mode,
                isConnected: isConnected
            )
            NotificationsView(
                store: stores.notifications,
                canDismiss: profile?.scope == .standard && !isOffline,
                isOffline: isOffline,
                canMutate: canMutate,
                mutationBlockedReason: blockedReason
            ) { item in
                router.openNotification(
                    item,
                    bots: stores.bots.state.bots,
                    projects: stores.projects.state.projects
                )
            }
            .onAppear { stores.notifications.send(.load) }
        case .settings, .workflowSettings, .connectionSettings, .deviceSettings, .permissionSettings:
            let settings = SettingsView(
                connection: stores.connection,
                bots: stores.bots,
                projects: stores.projects,
                accountFailover: stores.accountFailover,
                estopActive: stores.halt.state.estop.active,
                hostMode: stores.hostMode.state.status?.mode,
                onOpenQa: { router.push(.qaList) },
                onOpenHealthStudio: { router.push(.healthStudio) },
                onQuietHoursChanged: { stores.syncPushRegistration() },
                onOpenUsage: { router.isUsagePresented = true },
                onOpenIncidents: { router.push(.incidents) },
                onOpenCapabilities: { router.push(.capabilities) },
                onOpenResultCodes: { router.push(.resultCodes) },
                onOpenDesignReference: { router.push(.designReference($0)) },
                onPair: { router.isPairingPresented = true }
            )
            SettingsHub(
                settings: settings,
                router: router,
                initialPage: route.initialPreference,
                appUpdates: stores.appUpdates,
                isOnline: isHostReachableOnline,
                hasHostCliUpdate: hostCliUpdateAvailable
            )
        case .personalDevice:
            SettingsPersonalDeviceGate(
                connection: stores.connection,
                estopActive: stores.halt.state.estop.active
            )
        case .appUpdates:
            AppUpdateView(
                store: stores.appUpdates,
                isOnline: stores.networkReachability.isOnline,
                isHostOnline: isHostReachableOnline,
                connection: stores.connection,
                onDismissAfterDefer: router.dismissal(for: route)
            )
        case .designReference(let reference):
            switch reference {
            case .statusBadges: StatusBadgesReferenceView()
            case .botCharacters: BotCharactersReferenceView()
            case .workingCard: WorkingCardReferenceView()
            case .tabNavigation: TabNavigationReferenceView()
            case .tokens: TokensReferenceView()
            }
        case .usage:
            let usageShellBanner = stores.connection.state.requiresRepair || isHostLinkLineVisible
            UsageView(
                store: stores.usage,
                connection: stores.connection,
                isOnline: stores.networkReachability.isOnline,
                hasShellConnectionBanner: usageShellBanner,
                onPair: { router.isPairingPresented = true },
                onRetryConnection: retryHostLink
            )
            .onAppear { stores.usage.send(.load) }
            .onChange(of: usageShellBanner) { wasBanner, isBanner in
                if wasBanner && !isBanner {
                    stores.usage.send(.load)
                }
            }
        case .incidents:
            IncidentsView(store: stores.incidents).onAppear { stores.incidents.send(.load) }
        case .halt:
            GlobalHaltView(
                state: stores.halt.state,
                hasNoComputer: stores.connection.state.hasLoadedProfiles && stores.connection.state.activeProfile == nil
            ) { stores.halt.send($0) }
                .onAppear {
                    stores.halt.send(.cancelRelease)
                    stores.halt.send(.refresh)
                }
        case .capabilities:
            CapabilitiesView()
        case .resultCodes:
            ResultCodesView()
        }
    }

    @MainActor
    public static func runSnapshotPollLoop(
        isRealtimeOpen: Bool,
        intervalSeconds: TimeInterval = 20,
        sleep: @escaping @Sendable (TimeInterval) async throws -> Void = { seconds in
            try await Task.sleep(for: .seconds(seconds))
        },
        onCheckStaleness: (@MainActor () -> Void)? = nil,
        refresh: @MainActor () -> Void
    ) async {
        while !Task.isCancelled {
            do {
                try await sleep(intervalSeconds)
            } catch {
                break
            }
            guard !Task.isCancelled else { break }
            onCheckStaleness?()
            if !isRealtimeOpen {
                refresh()
            }
        }
    }

    static func showsAdaptiveControlStrip(
        tier: NaraLayoutTier,
        isOnChat: Bool,
        hidesTabsForCompactQuestion: Bool,
        rightPanelOpen: Bool
    ) -> Bool {
        tier != .phone || (isOnChat && (!hidesTabsForCompactQuestion || rightPanelOpen))
    }

    static func isPhoneRightPanelVisible(
        tier: NaraLayoutTier,
        rightPanelOpen: Bool
    ) -> Bool {
        tier == .phone && rightPanelOpen
    }

    static func handleHostResourcesEvent(
        _ event: HostResourcesRealtimeEvent,
        hostId: String,
        sawInitialHostResync: inout Bool,
        sendHostResources: (HostResourcesIntent) -> Void,
        shouldPoll: Bool,
        refreshData: () -> Void,
        recheckHealthIfNeeded: () -> Void = {}
    ) {
        switch event {
        case .changed(let payload):
            sendHostResources(.realtimeChanged(hostId: hostId, payload: payload))
            if shouldPoll {
                recheckHealthIfNeeded()
            }
        case .reconnected:
            sendHostResources(.reconnected)
            if sawInitialHostResync, shouldPoll {
                refreshData()
            } else if shouldPoll {
                recheckHealthIfNeeded()
            }
            sawInitialHostResync = true
        case .disconnected:
            sendHostResources(.setOffline(true))
        }
    }
}

private struct HostHealthRecoveryModifier: ViewModifier {
    let stores: AppStores

    func body(content: Content) -> some View {
        content
            .onChange(of: stores.networkReachability.isOnline, initial: true) { wasOnline, isOnline in
                let offline = !isOnline || stores.connection.state.requiresRepair || stores.connection.state.activeProfile == nil
                stores.hostResources.send(.setOffline(offline))
                if !wasOnline,
                   isOnline,
                   stores.shouldPoll,
                   AppStores.shouldRecheckHealthOnRecovery(stores.connection.state) {
                    stores.connection.send(.checkHealth)
                }
            }
            .onChange(of: stores.hostLink.phase) { _, phase in
                if phase == .connected,
                   stores.shouldPoll,
                   AppStores.shouldRecheckHealthOnRecovery(stores.connection.state) {
                    stores.connection.send(.checkHealth)
                }
            }
    }
}

struct ProjectPermissionSettingsView: View {
    let project: ProjectSummary
    let store: ProjectsStore
    let connection: ConnectionStore
    let open: (ProjectSessionSummary, ProjectSummary) -> Void
    let onNewSession: (ProjectSummary) -> Void
    @State private var page: ProjectPage = .environment

    var body: some View {
        ScrollView {
            ProjectWorkspace(
                project: project,
                store: store,
                connection: connection,
                open: open,
                onNewSession: onNewSession,
                page: $page
            )
            .padding(AgentFlowSpace.u4)
        }
        .navigationTitle("\(project.name) 권한 설정")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .accessibilityIdentifier("project-permission-settings-screen")
    }
}

struct GeneralProjectRedirectWorkspace: View {
    let project: ProjectSummary
    let store: ProjectsStore
    let connection: ConnectionStore
    let open: (ProjectSessionSummary, ProjectSummary) -> Void
    let onNewSession: (ProjectSummary) -> Void
    @State private var page: ProjectPage = .overview
    @State private var notice: String? = ProjectPage.generalTabRedirectMessage

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if let notice {
                    NaraNote(
                        message: notice,
                        tone: .neutral,
                        actionTitle: NaraCopy.closeAction,
                        onAction: { self.notice = nil }
                    )
                    .accessibilityIdentifier("project-diff-general-redirect-notice")
                }
                ProjectWorkspace(
                    project: project,
                    store: store,
                    connection: connection,
                    open: open,
                    onNewSession: onNewSession,
                    page: $page
                )
            }
            .padding(AgentFlowSpace.u4)
        }
    }
}
