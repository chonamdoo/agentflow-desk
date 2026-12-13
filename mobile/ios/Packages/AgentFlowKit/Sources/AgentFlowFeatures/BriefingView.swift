import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct BriefingView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    private let board: BoardStore
    private let orchestrator: OrchestratorStore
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
    private let onOpenProjectSession: (String, String, String) -> Void
    private let onOpenQa: () -> Void
    private let onOpenNotifications: () -> Void
    private let onOpenHalt: () -> Void
    private let onOpenSettings: () -> Void
    private let onOpenAppUpdates: () -> Void
    private let onPair: () -> Void

    private enum PendingDeviceUpdateAction {
        case openUpdates
        case openPair
        case openSettings
    }

    @FocusState private var composerFocused: Bool
    @State private var quickAccessPresented = false
    @State private var deviceUpdateMenuPresented = false
    @State private var pendingDeviceUpdateAction: PendingDeviceUpdateAction?
    @State private var pendingOpenUpdatesAfterQuickAccess = false
    @State private var choosingTarget = false
    @State private var searching = false
    @State private var needsTarget = false
    @AppStorage("home.showSuggestions") private var suggestions = true
    @AppStorage("home.sendSuggestion") private var immediate = false
    @State private var pendingQuickAccessAction: HomeQuickAccessAction?
    @State private var attentionExpanded = false

    public init(
        board: BoardStore,
        orchestrator: OrchestratorStore,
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
        onOpenProjectSession: @escaping (String, String, String) -> Void = { _, _, _ in },
        onOpenQa: @escaping () -> Void = {},
        onOpenNotifications: @escaping () -> Void = {},
        onOpenHalt: @escaping () -> Void = {},
        onOpenSettings: @escaping () -> Void = {},
        onOpenAppUpdates: @escaping () -> Void = {},
        onPair: @escaping () -> Void = {}
    ) {
        self.board = board
        self.orchestrator = orchestrator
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
        self.onOpenProjectSession = onOpenProjectSession
        self.onOpenQa = onOpenQa
        self.onOpenNotifications = onOpenNotifications
        self.onOpenHalt = onOpenHalt
        self.onOpenSettings = onOpenSettings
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
                if state.messages.isEmpty {
                    idleCanvas(
                        minHeight: max(260, proxy.size.height - AgentFlowSpace.u3),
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
        .screenBackground(palette)
        .safeAreaInset(edge: .top, spacing: 0) {
            HomeTopChrome(
                title: state.selectedProjectName ?? "홈",
                pillState: topPill,
                hasAttentionDot: unreadCount > 0 || qaPendingCount > 0,
                estopActive: estopActive,
                onOpenDrawer: {
                    composerFocused = false
                    quickAccessPresented = true
                },
                onTapPill: { handlePillAction(topPill.action) }
            )
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            VStack(spacing: AgentFlowSpace.u1) {
                HomeProjectRequestCardView(
                    state: state.projectRequestState,
                    onConfirmCandidate: { candidate in
                        guard connection.state.canEditWorkspace, !estopActive else { return }
                        orchestrator.send(.confirmProjectCandidate(candidate))
                    },
                    onDismiss: { orchestrator.send(.dismissProjectRequestCard) },
                    onOpenSession: onOpenProjectSession
                )

                if isConnected, let projects {
                    HStack {
                        Button {
                            composerFocused = false
                            choosingTarget = true
                        } label: {
                            Label(needsTarget ? "받는 곳 다시 선택" : state.selectedProjectName ?? "홈 전체", systemImage: state.selectedProjectId == nil ? "house" : "folder")
                                .multilineTextAlignment(.leading)
                                .lineLimit(2)
                            Image(systemName: "chevron.up.chevron.down")
                        }
                        .frame(minHeight: 44)
                        .disabled(state.isSending)
                        .accessibilityIdentifier("home-project-target")
                        Spacer()
                        Button { searching = true } label: {
                            Label("전체 검색", systemImage: "magnifyingglass").labelStyle(.iconOnly).frame(width: 44, height: 44)
                        }
                        .keyboardShortcut("k")
                    }
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .sheet(isPresented: $choosingTarget, onDismiss: { composerFocused = true }) {
                        ProjectChooser(store: projects, connection: connection, selected: state.selectedProjectId, home: true, choose: target)
                    }
                    .sheet(isPresented: $searching) {
                        TranscriptSearch(store: projects, connection: connection) { session, project in
                            searching = false
                            onOpenProjectSession(project.id, project.name, session.id)
                        }
                    }
                }

                UnifiedChatComposer(
                    text: Binding(
                        get: { state.composerText },
                        set: { orchestrator.send(.updateComposer($0)) }
                    ),
                    placeholder: HomeComposerStateHelper.placeholder,
                    isSending: state.isSending,
                    canSend: canSubmit && HomeComposerStateHelper.canSend(
                        text: state.composerText,
                        isConnected: isConnected,
                        isSending: state.isSending
                    ),
                    isFocused: $composerFocused,
                    quickActions: HomeComposerStateHelper.quickActions(isConnected: isConnected).filter {
                        if case .fillPrompt = $0.destination { return suggestions }
                        return true
                    },
                    onQuickAction: handleComposerQuickAction,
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
                    textFieldIdentifier: "home-composer-field",
                    sendButtonIdentifier: "home-composer-send",
                    onSubmit: submitPrompt
                )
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
        .onChange(of: connection.state.activeProfile?.id) { _, _ in
            needsTarget = false
            quickAccessPresented = false
            deviceUpdateMenuPresented = false
            pendingDeviceUpdateAction = nil
            choosingTarget = false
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
        .sheet(isPresented: $quickAccessPresented, onDismiss: executePendingQuickAccess) {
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
                    composerFocused = true
                },
                installedVersion: appUpdates?.state.installed.version ?? InstalledAppIdentity.current().version,
                availableUpdateVersion: appUpdates?.state.availableSnapshot?.latestVersion,
                onOpenAppUpdates: {
                    pendingOpenUpdatesAfterQuickAccess = true
                    quickAccessPresented = false
                }
            )
            .presentationDetents([.fraction(0.75), .large])
            .presentationContentInteraction(.scrolls)
            .presentationDragIndicator(.visible)
            .presentationCornerRadius(AgentFlowRadius.xl2)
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
        minHeight: CGFloat,
        boardState: BoardState,
        orchestratorState: OrchestratorState,
        isConnected: Bool
    ) -> some View {
        let idlePill = HomeConnectionPillState.resolveIdleBanner(
            isConnected: isConnected,
            pendingConfirmations: boardState.titleCount
        )

        return VStack(spacing: AgentFlowSpace.u4) {
            if !isConnected {
                Spacer(minLength: AgentFlowSpace.u6)
                HomeIdleHero(
                    greeting: HomeGreeting.greeting(for: Date()),
                    idlePill: idlePill,
                    onTapPill: handlePillAction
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
            if let profile = connection.state.activeProfile {
                HomeRequestGuide(
                    host: profile.label,
                    live: connection.state.health?.ok == true && !connection.state.requiresRepair,
                    projects: projects?.state.projects ?? [],
                    selectedProjectId: orchestratorState.selectedProjectId,
                    showExamples: suggestions && orchestratorState.composerText.isEmpty && !orchestratorState.isSending && !orchestratorState.isAwaitingReply,
                    onSearch: projects == nil ? nil : { searching = true },
                    onOpenSession: onOpenProjectSession,
                    onEdit: { prompt in
                        guard orchestrator.state.composerText.isEmpty, !orchestrator.state.isSending else { return }
                        orchestrator.send(.updateComposer(prompt))
                        composerFocused = true
                    }
                )
            }
            Spacer(minLength: AgentFlowSpace.u6)
        }
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.bottom, AgentFlowSpace.u2)
        .frame(maxWidth: .infinity, minHeight: minHeight)
    }

    private func conversationCanvas(
        boardState: BoardState,
        orchestratorState: OrchestratorState,
        isConnected: Bool
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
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

            ForEach(orchestratorState.messages) { message in
                Group {
                    if message.isError {
                        RefusalNoticeBanner(title: "실행 오류", detail: message.text)
                    } else if message.role == .user {
                        HomeUserBubble(text: message.text)
                    } else {
                        HomeAssistantProse(text: message.text)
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

    private var footer: String {
        if needsTarget { return "선택한 프로젝트가 없습니다. 받는 곳을 다시 선택하세요." }
        if estopActive { return "긴급 중지 중입니다." }
        if !connection.state.canEditWorkspace { return "연결 상태와 쓰기 권한을 확인하세요." }
        if let name = orchestrator.state.selectedProjectName ?? parseHomeProjectDirective(orchestrator.state.composerText)?.projectName {
            return "\(name) · 담당 PM에게 요청"
        }
        return "홈 에이전트 · 읽기 전용 · 파일이 바뀌지 않습니다."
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
        needsTarget = false
    }

    private func syncTargets(_ updated: [ProjectSummary]) {
        if let id = orchestrator.state.selectedProjectId, !updated.contains(where: { $0.id == id }) {
            needsTarget = true
        }
        orchestrator.send(.syncAvailableProjects(updated))
    }

    private func submitPrompt() {
        guard canSubmit, HomeComposerStateHelper.canSend(
            text: orchestrator.state.composerText,
            isConnected: connection.state.activeProfile != nil,
            isSending: orchestrator.state.isSending
        ) else {
            return
        }
        composerFocused = false
        orchestrator.send(.submitPrompt)
    }

    private func handleComposerQuickAction(_ destination: HomeComposerQuickAction.Destination) {
        switch destination {
        case .fillPrompt(let prompt):
            guard connection.state.activeProfile != nil else {
                composerFocused = false
                onPair()
                return
            }
            orchestrator.send(.updateComposer(prompt))
            if immediate && canSubmit && !orchestrator.state.isSending {
                submitPrompt()
            } else {
                composerFocused = true
            }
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

    private func executePendingQuickAccess() {
        if pendingOpenUpdatesAfterQuickAccess {
            pendingOpenUpdatesAfterQuickAccess = false
            onOpenAppUpdates()
            return
        }
        guard let action = pendingQuickAccessAction else { return }
        pendingQuickAccessAction = nil
        switch action {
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

private struct HomeRequestGuide: View {
    @Environment(\.colorScheme) private var colorScheme
    @ScaledMetric(relativeTo: .title2) private var titleSize: CGFloat = 25
    let host: String
    let live: Bool
    let projects: [ProjectSummary]
    let selectedProjectId: String?
    let showExamples: Bool
    let onSearch: (() -> Void)?
    let onOpenSession: (String, String, String) -> Void
    let onEdit: (String) -> Void

    private var recent: ProjectSessionSummary? {
        projects.lazy
            .filter { selectedProjectId == nil || $0.id == selectedProjectId }
            .flatMap { project in project.sessions.lazy.filter { !$0.isArchived && $0.projectId == project.id } }
            .max { ($0.updatedAt ?? .distantPast) < ($1.updatedAt ?? .distantPast) }
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let session = recent
        let failed = session?.statusTone == .failed
        let recentTint = failed ? palette.needs : palette.accent
        let recentShape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text("무엇을 맡길까요?").font(.system(size: titleSize, weight: .bold)).foregroundStyle(palette.fg)
            Label(live ? "\(host) · 연결됨" : host, systemImage: "laptopcomputer")
                .font(.subheadline).foregroundStyle(palette.fg3)
            if let onSearch {
                HStack {
                    if session != nil {
                        Text(failed ? "이어서 확인할 일" : "최근 대화").font(.headline)
                    }
                    Spacer()
                    Button(action: onSearch) {
                        HStack(spacing: AgentFlowSpace.u1) {
                            Text("전체 대화")
                            Image(systemName: "chevron.right").font(.caption)
                        }.font(.subheadline).frame(minHeight: 44)
                    }.foregroundStyle(palette.accent)
                }
            }
            if let session, let project = projects.first(where: { $0.id == session.projectId }) {
                Button {
                    onOpenSession(project.id, project.name, session.id)
                } label: {
                    HStack(spacing: AgentFlowSpace.u3) {
                        Image(systemName: failed ? "exclamationmark.triangle" : "clock")
                            .foregroundStyle(recentTint)
                            .frame(width: 34, height: 34)
                            .background(recentTint.opacity(0.14), in: RoundedRectangle(cornerRadius: AgentFlowRadius.sm))
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            Text(session.title).font(.subheadline.weight(.semibold)).lineLimit(2)
                            Text("\(project.name) · \(session.statusLabelKo) · 이전 대화 열기")
                                .font(.footnote).foregroundStyle(palette.fg3)
                        }.frame(maxWidth: .infinity, alignment: .leading)
                        Image(systemName: "chevron.right").font(.caption).foregroundStyle(palette.fg3)
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(minHeight: 70)
                    .background(palette.s1, in: recentShape)
                    .overlay(recentShape.strokeBorder(palette.line, lineWidth: 1))
                    .contentShape(recentShape)
                }.buttonStyle(.plain)
            }
            if showExamples {
                Text("새 요청 예시").font(.headline).padding(.top, AgentFlowSpace.u3)
                HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                    example("주요 폴더와 처음 읽을 파일을 알려 줘", icon: "folder", tint: palette.accent, palette: palette)
                    example("최근 변경에서 주의할 부분을 짚어 줘", icon: "list.bullet", tint: palette.running, palette: palette)
                }.fixedSize(horizontal: false, vertical: true)
                Text("누르면 입력창에서 수정할 수 있어요.").font(.footnote).foregroundStyle(palette.fg3)
            }
        }
        .foregroundStyle(palette.fg)
        .multilineTextAlignment(.leading)
    }

    private func example(_ prompt: String, icon: String, tint: Color, palette: AgentFlowPalette) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg)
        return Button {
            onEdit(prompt)
        } label: {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Image(systemName: icon).foregroundStyle(tint)
                    .frame(width: 36, height: 36)
                    .background(tint.opacity(0.12), in: RoundedRectangle(cornerRadius: AgentFlowRadius.sm))
                Text(prompt).font(.subheadline.weight(.medium)).lineSpacing(3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .padding(AgentFlowSpace.u4)
            .background(palette.s1, in: shape)
            .overlay(shape.strokeBorder(palette.line, lineWidth: 1))
            .contentShape(shape)
        }
        .buttonStyle(.plain)
        .accessibilityHint("입력창에 초안을 채웁니다. 전송하지 않습니다.")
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
                VStack(alignment: .leading, spacing: 2) {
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
            .overlay(cardShape.strokeBorder(palette.line, lineWidth: 1))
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
                                        .strokeBorder(palette.line2, lineWidth: 1)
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
            .overlay(cardShape.strokeBorder(palette.needs.opacity(0.42), lineWidth: 1))
            .padding(.horizontal, AgentFlowSpace.u4)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("home-project-ambiguity-card")
        case .delivered(_, let projectId, let projectName, let sessionId, let content):
            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: "checkmark.circle.fill")
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.done)
                VStack(alignment: .leading, spacing: 2) {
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
            .overlay(cardShape.strokeBorder(palette.done.opacity(0.38), lineWidth: 1))
            .padding(.horizontal, AgentFlowSpace.u4)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("home-project-request-delivered")
        case .error(let targetLabel, _, let message):
            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: "exclamationmark.circle.fill")
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.failed)
                VStack(alignment: .leading, spacing: 2) {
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
            .overlay(cardShape.strokeBorder(palette.failed.opacity(0.40), lineWidth: 1))
            .padding(.horizontal, AgentFlowSpace.u4)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("home-project-request-error")
        }
    }
}
