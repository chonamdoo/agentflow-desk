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
    @Bindable private var router: AppRouter
    @State private var projectNotes = ProjectNotes()
    @State private var drawerPresented = false
    @State private var drawerSearching = false
    @State private var switchingProject = false
    @State private var showingStatusMenu = false
    private let lastChats = LastChatStore()
    @State private var keyboardVisible = false
    @AppStorage("desk.appearance") private var appearance = "system"
    private let stores: AppStores

    public init(router: AppRouter, stores: AppStores) {
        self.router = router
        self.stores = stores
    }

    public var body: some View {
        GeometryReader { geometry in
            shell(layout: AgentFlowTabLayout(windowWidth: geometry.size.width))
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
        .providerDirectory(from: stores.connection)
        .environment(\.searchHitHost, SearchHitHost(stores: stores))
        .environment(router)
        .onChange(of: DirectoryScope(stores.connection.state), initial: true) { previous, scope in
            if previous != scope { router.reconcileProjects([]) }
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
        let project = stores.projects.state.projects.first { $0.id == projectId }
        let title = project?.openableSessions.first { $0.id == sessionId }?.title ?? "\(projectName) PM"
        if router.selectedTab == .home {
            router.showChat(.session(projectId: projectId, sessionId: sessionId, projectName: projectName, title: title))
        } else {
            router.push(.projectSession(projectId: projectId, sessionId: sessionId, projectName: projectName, initialTitle: title))
        }
    }

    private var needsChat: Bool {
        guard stores.connection.state.activeProfile != nil, !stores.projects.state.projects.isEmpty else { return false }
        let draft = stores.orchestrator.state
        return router.chat == .unopened
            || (router.chat == .newChat && draft.selectedProjectId == nil && !draft.needsTargetReselection)
    }

    private var currentChat: LastChat? {
        if let opened = router.openedSession ?? router.openedWorkTask { return opened }
        switch router.chat {
        case .unopened: return nil
        case .overall: return nil
        case .newChat: return stores.orchestrator.state.selectedProjectId.map { LastChat(projectId: $0, sessionId: nil) }
        case .session(let projectId, let sessionId, _, _): return LastChat(projectId: projectId, sessionId: sessionId)
        }
    }

    private func chatRoot(_ start: ChatStart) -> ChatRoot {
        if let session = start.session {
            return .session(
                projectId: start.project.id, sessionId: session.id, projectName: start.project.name, title: session.title
            )
        }
        if !stores.orchestrator.state.isSending {
            stores.orchestrator.send(.dismissProjectRequestCard)
            stores.orchestrator.send(.selectProjectTarget(id: start.project.id, name: start.project.name))
        }
        return .newChat
    }

    private func openLastChat() {
        guard needsChat, let profile = stores.connection.state.activeProfile,
              let start = ChatStart.resolve(stores.projects.state.projects, last: lastChats.chat(on: profile.id)) else { return }
        router.chat = chatRoot(start)
    }

    private func startNewChat(_ project: ProjectSummary) {
        guard stores.projects.state.projects.contains(where: { $0.id == project.id }) else { return }
        router.showChat(chatRoot(ChatStart(project: project, session: nil)))
    }

    private func openOverallChat() {
        guard !ChatStart.waitsForSend(nil, stores.orchestrator.state) else { return }
        stores.orchestrator.send(.dismissProjectRequestCard)
        stores.orchestrator.send(.selectProjectTarget(id: nil, name: nil))
        router.showChat(.overall)
    }

    private func switchProject(_ project: ProjectSummary?) {
        guard let project else { return openOverallChat() }
        guard let start = ChatStart.resolve([project], last: nil) else { return }
        router.showChat(chatRoot(start))
    }

    private func openDeliveredChat() {
        guard router.chat == .newChat,
              case .delivered(_, let projectId, let projectName, let sessionId, _) = stores.orchestrator.state.projectRequestState
        else { return }
        stores.orchestrator.send(.dismissProjectRequestCard)
        stores.projects.send(.load)
        let project = stores.projects.state.projects.first { $0.id == projectId }
        router.chat = .session(
            projectId: projectId,
            sessionId: sessionId,
            projectName: projectName,
            title: project?.sessions.first { $0.id == sessionId }?.title ?? "\(projectName) PM"
        )
    }

    private func newSession(_ project: ProjectSummary) {
        router.push(.newProjectSession(projectId: project.id, projectName: project.name))
    }

    private var chatStatus: HomeConnectionPillState {
        .resolve(stores.connection.state, pendingConfirmations: stores.board.state.titleCount)
    }

    private func openChatStatus() {
        switch chatStatus.action {
        case .pair: router.isPairingPresented = true
        case .openConfirmations: router.selectedTab = .confirmations
        case .openSettings: showingStatusMenu = true
        }
    }

    private func newChatWaits(_ project: ProjectSummary) -> Bool {
        stores.orchestrator.state.isSending && project.id != stores.orchestrator.state.selectedProjectId
    }

    private func workspaceDrawer(
        currentProjectId: String?,
        waits: @escaping (ProjectSummary) -> Bool = { _ in false },
        onTarget: @escaping (ProjectSummary) -> Void
    ) -> WorkspaceDrawer {
        WorkspaceDrawer(
            quickAccessPresented: $drawerPresented,
            searching: $drawerSearching,
            onTarget: onTarget,
            orchestrator: stores.orchestrator,
            currentProjectId: currentProjectId,
            waits: waits,
            connection: stores.connection,
            projects: stores.projects,
            appUpdates: stores.appUpdates,
            unreadCount: stores.notifications.state.unreadCount,
            qaPendingCount: stores.qa.state.awaitingApprovalCount,
            estopActive: stores.halt.state.estop.active,
            onOpenConfirmations: { router.selectedTab = .confirmations },
            onOpenProjects: openProjects,
            onOpenWork: { router.push(.projectWork(projectId: $0)) },
            onOpenWorkflow: { router.push(.workflowSettings) },
            onOpenConnections: { router.push(.connectionSettings) },
            onOpenDiagnostics: { router.push(.healthStudio) },
            onOpenProjectSession: openProjectSession,
            onOpenQa: { router.push(.qaList) },
            onOpenNotifications: { router.push(.notifications) },
            onOpenHalt: { router.push(.halt) },
            onOpenSettings: { router.push(.settings) },
            onNewSession: newSession,
            onOpenBots: openBots,
            onOpenSchedules: { router.push(.schedules) },
            onOpenUsage: { router.push(.usage) },
            onOpenAppUpdates: { router.push(.appUpdates) },
            onPair: { router.isPairingPresented = true }
        )
    }

    private func chatHeader(title: String, subtitle: String?, canSwitch: Bool) -> some View {
        VStack(spacing: 0) {
            HomeTopChrome(
                title: title,
                subtitle: subtitle,
                pillState: chatStatus,
                hasAttentionDot: stores.notifications.state.unreadCount > 0 || stores.qa.state.awaitingApprovalCount > 0,
                estopActive: stores.halt.state.estop.active,
                onOpenDrawer: { drawerPresented = true },
                onTapPill: openChatStatus,
                onChooseProject: canSwitch ? { switchingProject = true } : nil
            )
            if stores.appUpdates.state.showsHomeNotice,
               let version = stores.appUpdates.state.availableSnapshot?.latestVersion {
                AppUpdateNoticeBanner(version: version) { router.push(.appUpdates) }
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .padding(.bottom, AgentFlowSpace.u1)
            }
        }
    }

    private func conversationTitles(
        _ sessionId: String, projectName: String, fallback: String
    ) -> (title: String, subtitle: String?) {
        let title = sessionTitle(sessionId, fallback: fallback)
        return projectName.isEmpty ? (title, nil) : (projectName, title)
    }

    private func sessionTitle(_ sessionId: String, fallback: String) -> String {
        let live = stores.projectSession.state.session
        let title = live?.id == sessionId ? live?.title : cachedSession(sessionId)?.title
        return title.flatMap { $0.isEmpty ? nil : $0 } ?? fallback
    }

    private func cachedSession(_ sessionId: String) -> ProjectSessionSummary? {
        stores.projects.state.projects.flatMap(\.openableSessions).first { $0.id == sessionId }
    }

    private func sessionView(projectId: String, sessionId: String, projectName: String, title: String) -> ProjectSessionView {
        let connection = stores.connection.state
        var view = ProjectSessionView(
            sessionId: sessionId,
            projectName: projectName,
            initialTitle: title,
            store: stores.projectSession,
            modelRepository: stores.composerModelRepository,
            realtimeClient: stores.roomRealtimeClient,
            cachedSession: router.knownConversation(sessionId, projectId: projectId, projects: stores.projects.state.projects),
            sessionScope: connection.activeProfile?.scope,
            estopActive: stores.halt.state.estop.active,
            hostMode: stores.hostMode.state.status?.mode,
            hostId: connection.activeProfile?.id,
            projectId: projectId.isEmpty ? nil : projectId,
            workItemsAuthContextKey: "\(connection.activeProfile?.id ?? "offline"):\(connection.pairedGeneration):\(connection.activeProfile?.scope.rawValue ?? "none"):\(connection.shouldPollInForeground ? "1" : "0")",
            workItemsRepository: connection.workspace?.workItemsRepository(),
            projectsStore: stores.projects,
            connectionStore: stores.connection,
            recallClient: connection.workspace?.conversationRecallClient()
        )
        view.workTasks = workTasks(projectId: projectId, projectName: projectName)
        return view
    }

    func workTasks(projectId: String, projectName: String) -> WorkTasksUi? {
        let connection = stores.connection.state
        guard stores.projects.state.serverCapabilities.supportsWorkTasks,
              let profile = connection.activeProfile, let workspace = connection.workspace else { return nil }
        return WorkTasksUi(
            model: stores.workTasks,
            repository: workspace,
            contextKey: "\(profile.id):\(connection.pairedGeneration)",
            openTask: { task, sessionId in
                guard stores.projectSession.state.sessionId != sessionId else { return }
                router.openWorkTask(
                    .workTask(projectId: projectId, sessionId: sessionId, projectName: projectName, title: task.title)
                )
            },
            openPm: { pmSessionId in
                guard stores.projectSession.state.sessionId != pmSessionId else { return }
                router.returnToPm(.session(
                    projectId: projectId, sessionId: pmSessionId, projectName: projectName,
                    title: cachedSession(pmSessionId)?.title ?? "PM 대화"
                ))
            }
        )
    }

    @ViewBuilder
    private var chatTab: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        switch router.chat {
        case .session(let projectId, let sessionId, let projectName, let title):
            let titles = conversationTitles(sessionId, projectName: projectName, fallback: title)
            sessionView(projectId: projectId, sessionId: sessionId, projectName: projectName, title: title)
                .followingMovedSession { movedId in
                    stores.projects.send(.load)
                    router.followFromChat(
                        sessionId,
                        to: .projectSession(
                            projectId: projectId, sessionId: movedId,
                            projectName: projectName, initialTitle: title
                        )
                    )
                }
                .id(sessionId)
                .safeAreaInset(edge: .top, spacing: 0) {
                    chatHeader(title: titles.title, subtitle: titles.subtitle, canSwitch: true)
                        .background(palette.bg)
                }
                .modifier(workspaceDrawer(currentProjectId: projectId, waits: newChatWaits, onTarget: startNewChat))
                #if os(iOS)
                .toolbar(.hidden, for: .navigationBar)
                #endif
        case .unopened where stores.connection.state.activeProfile != nil:
            ChatOpeningView(
                state: stores.projects.state,
                onRetry: { stores.projects.send(.load) },
                onOpenProjects: openProjects
            )
            .safeAreaInset(edge: .top, spacing: 0) {
                chatHeader(title: "AgentFlow", subtitle: nil, canSwitch: false)
                    .background(palette.homeCanvas)
            }
            .modifier(workspaceDrawer(currentProjectId: nil, waits: newChatWaits, onTarget: startNewChat))
            #if os(iOS)
            .toolbar(.hidden, for: .navigationBar)
            #endif
        case .newChat, .overall, .unopened:
            briefing
        }
    }

    private var briefing: some View {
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
            newChatSelection: newChatSelection,
            onTarget: { router.chat = $0 == nil ? .overall : .newChat },
            onSwitchProject: switchProject,
            onOpenCard: open,
            onOpenConfirmations: { router.selectedTab = .confirmations },
            onOpenProjects: openProjects,
            onOpenWork: { projectId in
                router.push(.projectWork(projectId: projectId))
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
            onNewSession: newSession,
            onOpenBots: openBots,
            onOpenSchedules: { router.push(.schedules) },
            onOpenUsage: { router.push(.usage) },
            onOpenAppUpdates: { router.push(.appUpdates) },
            onPair: { router.isPairingPresented = true }
        )
    }

    private var newChatSelection: NewChatSelection {
        stores.connection.state.canEditWorkspace ? NewChatSelection(stores.accountFailover.state.settingsSlice) : .empty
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
            notifications: stores.notifications.state.items,
            approvals: stores.inbox.state.approvals,
            onRefreshRequests: { stores.reloadConversationRequests() },
            onOpen: open,
            onOpenSession: { session, project in router.openConversation(session, in: project) },
            onAttachMaterialToHome: stores.halt.state.estop.active ? nil : { project, draft in
                guard !stores.halt.state.estop.active, stores.connection.state.canEditWorkspace else { return }
                selection.wrappedValue = nil
                startNewChat(project)
                stores.orchestrator.send(.attachMaterial(draft))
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
            onOpenDrawer: { drawerPresented = true },
            onPair: { router.isPairingPresented = true }
        )
    }

    private var usesHomeCanvas: Bool {
        guard router.selectedTab == .home else { return false }
        if case .session = router.chat { return false }
        return true
    }

    private func shell(layout: AgentFlowTabLayout) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)

        let visibility = router.shellVisibility(layout: layout, keyboardVisible: keyboardVisible)
        return VStack(spacing: 0) {
            topShellBanner
            Group {
                switch router.selectedTab {
                case .home:
                    NavigationStack(path: $router.homePath) {
                        chatTab
                        .navigationDestination(for: AppRoute.self, destination: destination)
                    }
                case .confirmations:
                    NavigationStack(path: $router.confirmationsPath) {
                        BoardView(
                            board: stores.board,
                            connection: stores.connection,
                            unreadCount: stores.notifications.state.unreadCount,
                            estopActive: stores.halt.state.estop.active,
                            onOpenCard: open,
                            onOpenNotifications: { router.push(.notifications) },
                            onOpenHalt: { router.push(.halt) },
                            onOpenSettings: { router.push(.settings) },
                            onPair: { router.isPairingPresented = true }
                        )
                        .navigationDestination(for: AppRoute.self, destination: destination)
                    }
                case .projects:
                    NavigationStack(path: $router.projectsPath) {
                        projectsView(selection: $router.projectDetailId, work: false, layout: layout)
                            .modifier(workspaceDrawer(currentProjectId: nil) { project in
                                guard stores.projects.state.projects.contains(where: { $0.id == project.id }) else { return }
                                router.projectDetailId = project.id
                                stores.projects.send(.selectProject(project.id))
                            })
                            .navigationDestination(for: AppRoute.self, destination: destination)
                    }
                case .bots:
                    botStack(visibility: visibility)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)

            if visibility == .tabs {
                AgentFlowTabBar(
                    selection: router.selectedTab,
                    layout: layout,
                    confirmationsBadgeCount: stores.board.state.titleCount
                ) { router.selectedTab = $0 }
            }
        }
        .screenBackground(palette, surface: usesHomeCanvas ? palette.homeCanvas : palette.bg, regions: .all)
        .onChange(of: needsChat, initial: true) { _, _ in openLastChat() }
        .onChange(of: stores.orchestrator.state.projectRequestState) { _, _ in openDeliveredChat() }
        .onChange(of: currentChat) { _, chat in
            guard let chat, let profile = stores.connection.state.activeProfile else { return }
            lastChats.remember(chat, on: profile.id)
        }
        .onChange(of: router.openedSession) { _, opened in
            guard let opened, router.selectedTab != .home,
                  let project = stores.projects.state.projects.first(where: { $0.id == opened.projectId }),
                  let session = project.sessions.first(where: { $0.id == opened.sessionId }) else { return }
            router.chat = chatRoot(ChatStart(project: project, session: session))
        }
        .sheet(isPresented: $switchingProject) {
            ProjectChooser(
                store: stores.projects,
                connection: stores.connection,
                selected: currentChat?.projectId,
                title: "프로젝트 바꾸기",
                allTitle: HomeStartCopy.overallChat,
                allDetail: HomeStartCopy.overallChatDetail,
                allSelected: router.chat == .overall,
                waits: { ChatStart.waitsForSend($0, stores.orchestrator.state) },
                choose: switchProject
            )
        }
        .modifier(ChatStatusMenu(
            isPresented: $showingStatusMenu, router: router, connection: stores.connection, appUpdates: stores.appUpdates
        ))
        .onChange(of: stores.projects.state.projects.map(\.id)) { _, ids in
            router.reconcileProjects(Set(ids))
        }
        .environment(\.composerUsageSource, stores.connection.state.activeProfile.map {
            ComposerUsageSource(
                profile: $0,
                repository: stores.composerModelRepository,
                compactionRepository: stores.composerModelRepository,
                estopActive: stores.halt.state.estop.active,
                hostMode: stores.hostMode.state.status?.mode,
                workspace: stores.connection.state.workspace,
                generation: stores.connection.state.pairedGeneration
            )
        })
        .environment(\.materialAttachWaits) { [orchestrator = stores.orchestrator] projectId in
            orchestrator.state.isSending && projectId != orchestrator.state.selectedProjectId
        }
        .screenBackground(palette)
        .preferredColorScheme(appearance == "light" ? .light : appearance == "dark" ? .dark : nil)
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
            stores.connection.send(.cancelPendingPairing)
            if stores.connection.state.activeProfile != nil {
                stores.refreshAll()
            }
        }) {
            PairingFlowView(
                connection: stores.connection,
                hardwareSecureEnclaveAvailable: stores.isHardwareSecureEnclaveAvailable,
                onRegisterBiometrics: stores.registerBiometrics,
                onRequestNotifications: stores.requestNotificationPermission,
                onClose: {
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
        .onChange(of: router.pendingAppLink, initial: true) { _, link in
            if link?.deviceId != nil, stores.connection.state.devicesError != nil {
                stores.connection.send(.loadDevices)
            }
            openPendingAppLink()
        }
        .onChange(of: router.linkNavigationEpoch) { _, _ in
            drawerPresented = false
            switchingProject = false
            showingStatusMenu = false
            #if canImport(UIKit)
            for scene in UIApplication.shared.connectedScenes {
                guard let windowScene = scene as? UIWindowScene else { continue }
                for window in windowScene.windows where window.isKeyWindow {
                    if let presented = window.rootViewController?.presentedViewController,
                       !(presented is UIAlertController) {
                        window.rootViewController?.dismiss(animated: false)
                    }
                }
            }
            #endif
        }
        .onChange(of: stores.connection.state.hasCheckedDevices) { _, _ in openPendingAppLink() }
        .onChange(of: stores.connection.state.hasLoadedProfiles) { _, _ in openPendingAppLink() }
        .alert(
            "링크를 열 수 없습니다",
            isPresented: Binding(get: { router.linkNotice != nil }, set: { if !$0 { router.linkNotice = nil } })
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
        .onChange(of: stores.connection.state.activeProfile?.id) { previousProfileId, nextProfileId in
            if previousProfileId != nil { router.leavePreviousComputer() }
            stores.projects.send(.loaded([]))
            if nextProfileId != nil { stores.projects.send(.load) }
            stores.syncConnectionBoundary()
            if nextProfileId != nil {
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
        .task(id: stores.connection.state.activeProfile?.id) {
            guard stores.connection.state.activeProfile != nil else { return }
            for await event in stores.roomRealtimeClient.streamAccountFailoverEvents() {
                stores.accountFailover.send(.receivedRealtime(event))
            }
        }
        .background(
            AccountFailoverLimitSheetHost(store: stores.accountFailover) {
                router.push(.settings)
            }
        )
        .task(id: scenePhase == .active && stores.shouldPoll) {
            guard scenePhase == .active, stores.shouldPoll else { return }
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(20))
                guard !Task.isCancelled, scenePhase == .active, stores.shouldPoll else { break }
                stores.refreshData()
            }
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active, stores.shouldPoll { stores.refreshData() }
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
                    HStack(spacing: AgentFlowSpace.u2) {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                            Text("세션 인증이 만료되었습니다")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                            Text("자동 새로고침을 멈췄습니다. 기기를 다시 연결해 주세요.")
                                .font(AgentFlowFont.xxxs)
                                .opacity(0.85)
                        }
                        Spacer(minLength: 0)
                        Button("다시 연결") {
                            router.isPairingPresented = true
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                    }
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.vertical, AgentFlowSpace.u2)
                    .background(.ultraThinMaterial, ignoresSafeAreaEdges: .top)
                }
                HostModeBannerView(
                    state: stores.hostMode.state,
                    onResume: { stores.hostMode.send(.resume) },
                    onOpenDetail: { router.push(.hostModeResume) }
                )
            }
        }
        AccountFailoverToastHost(store: stores.accountFailover) {
            router.push(.settings)
        }
    }

    private var hasTopShellBanner: Bool {
        stores.connection.state.requiresRepair
            || stores.hostMode.state.showsBootHoldBanner
            || stores.hostMode.state.showsQuarantineNotice
            || stores.hostMode.state.showsRemoteAlive
    }

    private func open(_ card: BoardCard) {
        switch card.origin {
        case .approval(let approvalId):
            router.push(.approval(approvalId: approvalId))
        case .workTask(let projectId, let sessionId):
            router.push(
                AppRouter.workTaskRoute(
                    sessionId: sessionId, projectId: projectId, title: card.title, projects: stores.projects.state.projects
                )
            )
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
        case .projectSession(let projectId, let sessionId, let projectName, let initialTitle),
             .workTask(let projectId, let sessionId, let projectName, let initialTitle):
            let titles = conversationTitles(sessionId, projectName: projectName, fallback: initialTitle)
            sessionView(projectId: projectId, sessionId: sessionId, projectName: projectName, title: initialTitle)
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
                .id(sessionId)
                .toolbar {
                    ToolbarItem(placement: .principal) {
                        ConversationTitle(
                            title: titles.title,
                            subtitle: titles.subtitle,
                            onSwitchProject: { switchingProject = true }
                        )
                    }
                    ToolbarItem(placement: .primaryAction) {
                        ConversationStatusButton(
                            pillState: chatStatus, estopActive: stores.halt.state.estop.active, action: openChatStatus
                        )
                    }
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
                newChatSelection: newChatSelection,
                onNewChatAccountUsed: { stores.accountFailover.send(.newChatAccountUsed($0)) },
                onManageMemories: { router.push(.settings) },
                onCreatedSession: { created in
                    stores.projects.send(.load)
                    router.openCreatedSession(
                        created.id, title: created.title, projectId: projectId, projectName: projectName
                    )
                },
                onOpenExistingSession: { existingProjectId, existingProjectName, sessionId, fallbackTitle in
                    let project = stores.projects.state.projects.first { $0.id == existingProjectId }
                    let session = project?.openableSessions.first { $0.id == sessionId }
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
        case .thinkSession(let sessionId):
            ThinkSessionScreen(sessionId: sessionId, stores: stores)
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
                    stores.bots.send(.deleteBot(botId: botId))
                },
                onToggleRoutine: { routineId, paused in
                    stores.bots.send(.toggleRoutine(botId: botId, routineId: routineId, paused: paused))
                },
                onOpenSchedules: {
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
            SchedulesView(
                botRepo: stores.botRepo,
                bots: stores.bots.state.bots,
                sessionScope: stores.connection.state.activeProfile?.scope,
                estopActive: stores.halt.state.estop.active,
                hostMode: stores.hostMode.state.status?.mode,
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
            NotificationsView(store: stores.notifications) { item in
                router.openNotification(
                    item,
                    bots: stores.bots.state.bots,
                    projects: stores.projects.state.projects
                )
            }
            .onAppear { stores.notifications.send(.load) }
        case .settings, .workflowSettings, .connectionSettings, .deviceSettings:
            let settings = SettingsView(
                connection: stores.connection,
                bots: stores.bots,
                projects: stores.projects,
                accountFailover: stores.accountFailover,
                estopActive: stores.halt.state.estop.active,
                onOpenQa: { router.push(.qaList) },
                onOpenHealthStudio: { router.push(.healthStudio) },
                onOpenUsage: { router.push(.usage) },
                onOpenIncidents: { router.push(.incidents) },
                onOpenCapabilities: { router.push(.capabilities) },
                onOpenResultCodes: { router.push(.resultCodes) },
                onOpenDesignReference: { router.push(.designReference($0)) },
                onPair: { router.isPairingPresented = true }
            )
            SettingsHub(
                settings: settings,
                router: router,
                initialPage: route.initialPreference
            )
                .onAppear { stores.bots.send(.loadConnectors) }
        case .personalDevice:
            SettingsPersonalDeviceGate(
                connection: stores.connection,
                estopActive: stores.halt.state.estop.active
            )
        case .appUpdates:
            AppUpdateView(
                store: stores.appUpdates,
                isOnline: stores.networkReachability.isOnline,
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
            UsageView(store: stores.usage, connection: stores.connection).onAppear { stores.usage.send(.load) }
        case .incidents:
            IncidentsView(store: stores.incidents).onAppear { stores.incidents.send(.load) }
        case .halt:
            GlobalHaltView(state: stores.halt.state) { stores.halt.send($0) }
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
}
