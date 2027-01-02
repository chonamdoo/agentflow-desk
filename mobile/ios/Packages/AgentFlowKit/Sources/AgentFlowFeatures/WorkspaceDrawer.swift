import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

private struct HostCliUpdateAvailableKey: EnvironmentKey {
    static let defaultValue = false
}

private struct IsHostReachableOnlineKey: EnvironmentKey {
    static let defaultValue = true
}

extension EnvironmentValues {
    var hostCliUpdateAvailable: Bool {
        get { self[HostCliUpdateAvailableKey.self] }
        set { self[HostCliUpdateAvailableKey.self] = newValue }
    }

    var isHostReachableOnline: Bool {
        get { self[IsHostReachableOnlineKey.self] }
        set { self[IsHostReachableOnlineKey.self] = newValue }
    }
}

struct UpdateNoticeEnvironmentModifier: ViewModifier {
    let hostCliUpdateAvailable: Bool
    let isHostReachableOnline: Bool

    func body(content: Content) -> some View {
        content
            .environment(\.hostCliUpdateAvailable, hostCliUpdateAvailable)
            .environment(\.isHostReachableOnline, isHostReachableOnline)
    }
}

struct WorkspaceDrawer: ViewModifier {
    @Binding var quickAccessPresented: Bool
    @Binding var searching: Bool
    let onTarget: (ProjectSummary) -> Void
    let orchestrator: OrchestratorStore
    var usesHomeTarget = true
    let connection: ConnectionStore
    let projects: ProjectsStore?
    let appUpdates: AppUpdateStore?
    let unreadCount: Int
    let qaPendingCount: Int
    let estopActive: Bool
    let onOpenConfirmations: () -> Void
    let onOpenProjects: () -> Void
    let onOpenWork: (String) -> Void
    let onOpenWorkflow: () -> Void
    let onOpenConnections: () -> Void
    let onOpenDiagnostics: () -> Void
    let onOpenProjectSession: (String, String, String) -> Void
    let onOpenQa: () -> Void
    let onOpenNotifications: () -> Void
    let onOpenHalt: () -> Void
    let onOpenSettings: () -> Void
    let onNewSession: (ProjectSummary) -> Void
    let onOpenBots: () -> Void
    let onOpenSchedules: () -> Void
    let onOpenUsage: () -> Void
    let onOpenAppUpdates: () -> Void
    let onPair: () -> Void
    var bots: [BotSummary] = []
    var confirmationsCount = 0
    var isOnline = true
    var hasHostCliUpdate = false
    var onOpenBot: ((BotSummary) -> Void)?
    var onCreateBot: (() -> Void)?
    var onCreateGroup: (() -> Void)?
    @State private var showingRecent = false
    private enum ProjectAction: Identifiable {
        case work
        case newSession
        case addProject

        var id: Self { self }
    }

    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    @Environment(\.projectWorkspaceContext) private var workspaceContext
    @Environment(\.hostCliUpdateAvailable) private var envHostCliUpdateAvailable
    @Environment(\.isHostReachableOnline) private var envIsHostReachableOnline
    @State private var choosingFor: ProjectAction?
    @State private var pendingOpenUpdatesAfterQuickAccess = false
    @State private var pendingAddProjectAfterQuickAccess = false
    @State private var pendingQuickAccessAction: HomeQuickAccessAction?
    @State private var pinErrorMessage: String?

    private var effectiveOnline: Bool {
        isOnline && envIsHostReachableOnline
    }

    func body(content: Content) -> some View {
        let state = orchestrator.state
        let canEditOnline = connection.state.canEditWorkspace && effectiveOnline
        content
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
                    projectlessSessions: projects?.state.projectlessSessions ?? [],
                    onTarget: usesHomeTarget && state.isSending ? nil : { project in
                        onTarget(project)
                        quickAccessPresented = false
                    },
                    onOpenSession: { session, project in
                        let resolved = project ?? ProjectSessionProjection.projectlessPlaceholder(for: session)
                        quickAccessPresented = false
                        onOpenProjectSession(resolved.id, resolved.name, session.id)
                    },
                    onTogglePin: { session in
                        pinErrorMessage = nil
                        ConversationPinActions.toggle(
                            session: session,
                            projects: projects,
                            connection: connection,
                            onError: { pinErrorMessage = $0 }
                        )
                    },
                    canEditWorkspace: canEditOnline,
                    pinErrorMessage: pinErrorMessage,
                    onDismissPinError: { pinErrorMessage = nil },
                    installedVersion: appUpdates?.state.installed.version ?? InstalledAppIdentity.current().version,
                    availableUpdateVersion: effectiveOnline && appUpdates?.state.showsHomeNotice == true
                        ? appUpdates?.state.availableSnapshot?.latestVersion
                        : nil,
                    hasUpdateNotice: effectiveOnline && (appUpdates?.state.alertsEnabled == true) && (appUpdates?.state.showsHomeNotice == true || hasHostCliUpdate || envHostCliUpdateAvailable),
                    onOpenAppUpdates: {
                        pendingOpenUpdatesAfterQuickAccess = true
                        quickAccessPresented = false
                    },
                    selectedAccount: state.selectedModel?.isDefaultReset == true ? nil : state.selectedModel?.accountId,
                    workspaceAvailable: connection.state.activeProfile != nil && projects != nil,
                    bots: bots,
                    unreadCount: unreadCount,
                    confirmationsCount: confirmationsCount,
                    estopActive: estopActive,
                    onOpenBot: { bot in
                        quickAccessPresented = false
                        if let onOpenBot { onOpenBot(bot) } else { onOpenBots() }
                    },
                    onCreateBot: {
                        quickAccessPresented = false
                        if let onCreateBot { onCreateBot() } else { onOpenBots() }
                    },
                    onCreateGroup: {
                        quickAccessPresented = false
                        if let onCreateGroup { onCreateGroup() } else { onOpenBots() }
                    },
                    onAddProject: canEditOnline && projects != nil ? {
                        pendingAddProjectAfterQuickAccess = true
                        quickAccessPresented = false
                    } : nil
                )
            }
            .sheet(
                item: Binding(
                    get: { choosingFor },
                    set: { next in
                        if let next {
                            guard sheetCoordinator?.presentSheet(id: "drawer-project-\(next)") ?? true else { return }
                            choosingFor = next
                        } else {
                            if let current = choosingFor {
                                sheetCoordinator?.dismissSheet(id: "drawer-project-\(current)")
                            }
                            choosingFor = nil
                        }
                    }
                ),
                onDismiss: {
                    if let current = choosingFor {
                        sheetCoordinator?.dismissSheet(id: "drawer-project-\(current)")
                    }
                    choosingFor = nil
                }
            ) { action in
                if let projects {
                    ProjectChooser(
                        store: projects,
                        connection: connection,
                        selected: nil,
                        home: false,
                        allowsAll: false,
                        initialAdding: action == .addProject
                    ) { project in
                        if let project { open(action, for: project) }
                    }
                    .environment(\.isHostReachableOnline, effectiveOnline)
                    .onDisappear {
                        sheetCoordinator?.dismissSheet(id: "drawer-project-\(action)")
                    }
                }
            }
            .sheet(
                isPresented: Binding(
                    get: { showingRecent },
                    set: { next in
                        if next {
                            guard sheetCoordinator?.presentSheet(id: "drawer-recent") ?? true else { return }
                            showingRecent = true
                        } else {
                            sheetCoordinator?.dismissSheet(id: "drawer-recent")
                            showingRecent = false
                        }
                    }
                ),
                onDismiss: {
                    sheetCoordinator?.dismissSheet(id: "drawer-recent")
                    showingRecent = false
                }
            ) {
                if let projects {
                    RecentSessionsSheet(
                        projects: projects,
                        workspaceContext: workspaceContext,
                        onOpenSession: { project, session in
                            sheetCoordinator?.dismissSheet(id: "drawer-recent")
                            showingRecent = false
                            onOpenProjectSession(project.id, project.name, session.id)
                        },
                        onClose: {
                            sheetCoordinator?.dismissSheet(id: "drawer-recent")
                            showingRecent = false
                        }
                    )
                    .onDisappear {
                        sheetCoordinator?.dismissSheet(id: "drawer-recent")
                    }
                }
            }
            #if os(iOS)
            .fullScreenCover(
                isPresented: Binding(
                    get: { searching },
                    set: { next in
                        if next {
                            guard sheetCoordinator?.presentSheet(id: "drawer-search") ?? true else { return }
                            searching = true
                        } else {
                            sheetCoordinator?.dismissSheet(id: "drawer-search")
                            searching = false
                        }
                    }
                ),
                onDismiss: {
                    sheetCoordinator?.dismissSheet(id: "drawer-search")
                    searching = false
                }
            ) {
                if let projects {
                    TranscriptSearch(store: projects, connection: connection) { session, project in
                        sheetCoordinator?.dismissSheet(id: "drawer-search")
                        searching = false
                        onOpenProjectSession(project.id, project.name, session.id)
                    }
                    .onDisappear {
                        sheetCoordinator?.dismissSheet(id: "drawer-search")
                    }
                }
            }
            #else
            .sheet(
                isPresented: Binding(
                    get: { searching },
                    set: { next in
                        if next {
                            guard sheetCoordinator?.presentSheet(id: "drawer-search") ?? true else { return }
                            searching = true
                        } else {
                            sheetCoordinator?.dismissSheet(id: "drawer-search")
                            searching = false
                        }
                    }
                ),
                onDismiss: {
                    sheetCoordinator?.dismissSheet(id: "drawer-search")
                    searching = false
                }
            ) {
                if let projects {
                    TranscriptSearch(store: projects, connection: connection) { session, project in
                        sheetCoordinator?.dismissSheet(id: "drawer-search")
                        searching = false
                        onOpenProjectSession(project.id, project.name, session.id)
                    }
                    .onDisappear {
                        sheetCoordinator?.dismissSheet(id: "drawer-search")
                    }
                }
            }
            #endif
            .onChange(of: HostDraftScope(connection.state)) { _, _ in
                releaseDrawerSheets()
            }
            .onDisappear {
                releaseDrawerSheets(preserveSearch: searching)
            }
    }

    private func releaseDrawerSheets(preserveSearch: Bool = false) {
        if let current = choosingFor {
            sheetCoordinator?.dismissSheet(id: "drawer-project-\(current)")
        }
        sheetCoordinator?.dismissSheet(id: "drawer-project-work")
        sheetCoordinator?.dismissSheet(id: "drawer-project-newSession")
        sheetCoordinator?.dismissSheet(id: "drawer-project-addProject")
        sheetCoordinator?.dismissSheet(id: "drawer-recent")
        if !preserveSearch {
            sheetCoordinator?.dismissSheet(id: "drawer-search")
            searching = false
        }
        quickAccessPresented = false
        pendingQuickAccessAction = nil
        pendingOpenUpdatesAfterQuickAccess = false
        pendingAddProjectAfterQuickAccess = false
        choosingFor = nil
        showingRecent = false
    }

    private func open(_ action: ProjectAction, for project: ProjectSummary) {
        switch action {
        case .work: onOpenWork(project.id)
        case .newSession: onNewSession(project)
        case .addProject: onTarget(project)
        }
    }

    private func executePendingQuickAccess() {
        if pendingOpenUpdatesAfterQuickAccess {
            pendingOpenUpdatesAfterQuickAccess = false
            onOpenAppUpdates()
            return
        }
        if pendingAddProjectAfterQuickAccess {
            pendingAddProjectAfterQuickAccess = false
            guard connection.state.canEditWorkspace, effectiveOnline, projects != nil else { return }
            if sheetCoordinator?.presentSheet(id: "drawer-project-addProject") ?? true {
                choosingFor = .addProject
            }
            return
        }
        guard let action = pendingQuickAccessAction else { return }
        pendingQuickAccessAction = nil
        switch action {
        case .recent:
            if connection.state.activeProfile == nil { onPair() }
            else if projects != nil {
                if sheetCoordinator?.presentSheet(id: "drawer-recent") ?? true {
                    showingRecent = true
                }
            }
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
            if usesHomeTarget, let project = projects.state.projects.first(where: { $0.id == orchestrator.state.selectedProjectId }) {
                open(intent, for: project)
            } else if sheetCoordinator?.presentSheet(id: "drawer-project-\(intent)") ?? true {
                choosingFor = intent
            }
        case .search:
            if sheetCoordinator?.presentSheet(id: "drawer-search") ?? true {
                searching = true
            }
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
}

struct RecentSessionsSheet: View {
    @Environment(\.colorScheme) private var scheme
    let projects: ProjectsStore
    let workspaceContext: ProjectWorkspaceContext
    let onOpenSession: (ProjectSummary, ProjectSessionSummary) -> Void
    let onClose: () -> Void
    @State private var recentQuery = ""
    @State private var recentNeedsExpanded = false
    @State private var recentRunningExpanded = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        let projection = ProjectSessionProjection.build(
            projects: projects.state.projects,
            projectlessSessions: projects.state.projectlessSessions,
            notifications: workspaceContext.notifications,
            approvals: workspaceContext.approvals,
            query: recentQuery,
            filter: .all,
            readNotificationIds: workspaceContext.readNotificationIds,
            lastReadAt: workspaceContext.lastReadAt
        )
        NaraSheet(title: "최근 대화", onClose: onClose) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                let hasActiveFilter = !recentQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                WorkspaceSearchField(text: $recentQuery, prompt: "대화 또는 승인 제목 검색") {}
                if projection.items.isEmpty && !hasActiveFilter {
                    NaraNote(message: "최근 대화가 없어요.", tone: .neutral)
                } else {
                    NaraPrioritySessionGroupsView(
                        projection: projection,
                        needsYouExpanded: $recentNeedsExpanded,
                        runningExpanded: $recentRunningExpanded,
                        onOpen: { session, project in
                            onOpenSession(project, session)
                        },
                        onResetFilter: hasActiveFilter ? {
                            recentQuery = ""
                        } : nil
                    )
                }
                let regularItems = projection.items.filter { !$0.needsYou && !$0.isRunning }
                if !regularItems.isEmpty {
                    ForEach(regularItems) { entry in
                        NaraRow(
                            title: ProjectSessionProjection.displayTitle(for: entry.session),
                            subtitle: entry.project.name,
                            trailingText: nil,
                            state: entry.session.statusTone == .done ? .done : .normal,
                            action: {
                                onOpenSession(entry.project, entry.session)
                            }
                        ) {
                            ZStack(alignment: .topTrailing) {
                                Image(systemName: "bubble.left")
                                if entry.isUnread {
                                    Circle()
                                        .fill(palette.needs)
                                        .frame(width: AgentFlowSpace.u2, height: AgentFlowSpace.u2)
                                        .accessibilityLabel("안 읽음")
                                }
                            }
                        }
                    }
                }
            }
        }
        .onChange(of: recentQuery) { _, _ in
            if projection.needsYou.count <= ProjectSessionProjection.priorityGroupLimit {
                recentNeedsExpanded = false
            }
            if projection.running.count <= ProjectSessionProjection.priorityGroupLimit {
                recentRunningExpanded = false
            }
        }
    }
}
