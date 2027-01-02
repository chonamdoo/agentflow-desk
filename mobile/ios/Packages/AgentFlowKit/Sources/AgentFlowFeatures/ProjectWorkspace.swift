import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

enum ProjectPage: String, CaseIterable {
    case overview = "개요"
    case tasks = "이슈 · PR"
    case archive = "보관함"
    case environment = "새 세션 기본값"
    case github = "GitHub 연결"
    case pm = "담당 봇"
    case vision = "프로젝트 비전"

    static let tabs: [Self] = [.overview, .tasks, .pm]
    static let tools: [Self] = [.archive, .environment, .github, .vision]
    static let generalTabRedirectMessage = "일반 프로젝트에서는 작업 · PR 탭을 사용하지 않아 대화 화면으로 이동했어요."

    static func tabs(for project: ProjectSummary) -> [Self] {
        project.isGeneralProject ? [.overview, .pm] : tabs
    }

    static func tools(for project: ProjectSummary) -> [Self] {
        project.isGeneralProject ? [.archive, .environment, .vision] : tools
    }

    static func sanitizedPage(_ page: Self, for project: ProjectSummary) -> (page: Self, redirectedNotice: String?) {
        guard project.isGeneralProject, page == .tasks || page == .github else {
            return (page, nil)
        }
        return (.overview, generalTabRedirectMessage)
    }

    var tab: Self {
        Self.tabs.contains(self) ? self : .overview
    }

    func visibleTab(for project: ProjectSummary) -> Self {
        let allowed = Self.tabs(for: project)
        return allowed.contains(self) ? self : .overview
    }
}

extension ProjectSummary {
    func visibleManager(fallback: ProjectSessionSummary?) -> ProjectSessionSummary? {
        func belongs(_ item: ProjectSessionSummary) -> Bool {
            item.projectId == id && item.role == "pm" && !item.isArchived
        }
        let newest = sessions.filter(belongs).max { lhs, rhs in
            switch (lhs.createdAtDate, rhs.createdAtDate) {
            case let (left?, right?):
                if left != right {
                    return left < right
                }
                return (lhs.createdAt ?? "", lhs.id) < (rhs.createdAt ?? "", rhs.id)
            case (nil, .some):
                return true
            case (.some, nil):
                return false
            case (nil, nil):
                return (lhs.createdAt ?? "", lhs.id) < (rhs.createdAt ?? "", rhs.id)
            }
        }
        return newest ?? fallback.flatMap { belongs($0) ? $0 : nil }
    }
}

struct ProjectWorkspace: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.projectWorkspaceContext) private var envContext
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    @Environment(\.providerDirectory) private var providers
    let project: ProjectSummary
    let store: ProjectsStore
    let connection: ConnectionStore
    let open: ((ProjectSessionSummary, ProjectSummary) -> Void)?
    var onAttachMaterialToHome: ((ProjectSummary, AttachedMaterialDraft) -> Void)? = nil
    let onNewSession: ((ProjectSummary) -> Void)?
    var onArchiveNotice: ((SessionArchiveNotice) -> Void)? = nil
    @Binding var page: ProjectPage
    var contextOverride: ProjectWorkspaceContext? = nil
    @State private var action = WorkspaceAction()
    @State private var managing = false
    @State private var name = ""
    @State private var editingName = false
    @State private var disconnecting = false
    @State private var editingEnvironment = false
    @State private var browsingMaterials = false
    @State private var pm: ProjectSessionSummary?
    @State private var resolving = false
    @State private var sessionQuery = ""
    @State private var needsYouExpanded = false
    @State private var runningExpanded = false
    @State private var pinErrorMessage: String?
    @State private var localArchiveNotice: SessionArchiveNotice?
    @State private var generalTabRedirectNotice: String?

    private var activeContext: ProjectWorkspaceContext {
        contextOverride ?? envContext
    }

    private func enforceGeneralProjectPageBoundary() {
        let result = ProjectPage.sanitizedPage(page, for: project)
        if let notice = result.redirectedNotice {
            if page != result.page {
                page = result.page
            }
            if generalTabRedirectNotice != notice {
                generalTabRedirectNotice = notice
            }
        }
    }

    private func handleArchiveNotice(_ notice: SessionArchiveNotice) {
        if let onArchiveNotice {
            onArchiveNotice(notice)
        } else {
            localArchiveNotice = notice
        }
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        let context = activeContext
        let projection = ProjectSessionProjection.build(
            projects: [project],
            notifications: context.notifications,
            approvals: context.approvals,
            query: sessionQuery,
            filter: .all,
            readNotificationIds: context.readNotificationIds,
            lastReadAt: context.lastReadAt
        )
        let visibleTabs = ProjectPage.tabs(for: project)
        let visibleTools = ProjectPage.tools(for: project)
        let renderedPage: ProjectPage = ProjectPage.sanitizedPage(page, for: project).page
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            AgentFlowSegmentedTabs(visibleTabs, selected: renderedPage.visibleTab(for: project), label: \.rawValue, identifier: { "project-\($0)" }) { item in
                page = item
                managing = false
            }
            if let generalTabRedirectNotice {
                NaraNote(
                    message: generalTabRedirectNotice,
                    tone: .neutral,
                    actionTitle: NaraCopy.closeAction,
                    onAction: { self.generalTabRedirectNotice = nil }
                )
                .accessibilityIdentifier("project-general-tab-redirect-notice")
            }
            if renderedPage == .overview && !project.isGeneralProject {
                HStack(spacing: AgentFlowSpace.u3) {
                    pendingCount("열린 이슈")
                    pendingCount("열린 PR")
                }
            }
            if renderedPage.visibleTab(for: project) == .overview {
                Button {
                    managing.toggle()
                    if !managing { page = .overview }
                } label: {
                    HStack {
                        Text("프로젝트 관리").font(AgentFlowFont.ui.weight(.semibold))
                        Spacer()
                        Image(systemName: managing ? "chevron.up" : "chevron.down")
                            .font(AgentFlowFont.xxs)
                    }
                    .foregroundStyle(palette.fg2)
                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("project-manage")
                .accessibilityValue(managing ? "펼침" : "접힘")
                if managing {
                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                        ForEach(visibleTools, id: \.self) { item in
                            FilterChip(title: item.rawValue, isSelected: renderedPage == item) { page = item }
                                .accessibilityIdentifier("project-\(item)")
                        }
                    }
                    if renderedPage == .overview {
                        projectActions
                    } else {
                        SectionHeading(text: renderedPage.rawValue)
                    }
                }
            }
            if context.estopActive {
                NaraNote(
                    message: "\(UserFacingCopy.globalHaltLabel) 적용 중",
                    reason: "전체 정지가 해제될 때까지 새 대화를 시작할 수 없어요.",
                    tone: .failed
                )
                .accessibilityIdentifier("project-estop-note")
            }
            if !connection.state.canEditWorkspace {
                NaraNote(
                    message: "연결 상태나 권한 때문에 지금은 변경할 수 없어요.",
                    tone: .neutral
                )
            }
            if action.busy || resolving { ProgressView() }
            if let failure = action.failure {
                NaraNote(
                    message: "프로젝트를 확인하세요",
                    reason: failure,
                    tone: .failed,
                    actionTitle: NaraCopy.closeAction,
                    onAction: { action.failure = nil }
                )
            }
            switch renderedPage {
            case .overview:
                if let onNewSession {
                    Button {
                        onNewSession(project)
                    } label: {
                        Label("새 대화 시작", systemImage: "square.and.pencil")
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .disabled(context.estopActive)
                    .accessibilityIdentifier("project-new-session-button")
                }
                WorkspaceSearchField(text: $sessionQuery, prompt: "대화 또는 승인 제목 검색") {}
                if let pinErrorMessage {
                    NaraNote(
                        message: "고정 상태를 바꾸지 못했어요",
                        reason: pinErrorMessage,
                        tone: .failed,
                        actionTitle: "닫기",
                        onAction: { self.pinErrorMessage = nil }
                    )
                    .accessibilityIdentifier("project-pin-error")
                }
                NaraPrioritySessionGroupsView(
                    projection: projection,
                    needsYouExpanded: $needsYouExpanded,
                    runningExpanded: $runningExpanded,
                    prioritizePinned: true,
                    showsPinBadge: true,
                    onOpen: { session, targetProject in
                        open?(session, targetProject)
                    },
                    onResetFilter: !sessionQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? {
                        sessionQuery = ""
                    } : nil,
                    onTogglePin: connection.state.canEditWorkspace ? { session in
                        ConversationPinActions.toggle(
                            session: session,
                            projects: store,
                            connection: connection,
                            onError: { pinErrorMessage = $0 }
                        )
                    } : nil
                ) { entry in
                    SessionActions(
                        session: entry.session,
                        connection: connection,
                        onArchiveNotice: handleArchiveNotice
                    ) {
                        store.send(.load)
                    }
                }
                if let localArchiveNotice {
                    NaraNote(
                        message: localArchiveNotice.titleKo,
                        reason: localArchiveNotice.message,
                        tone: localArchiveNotice.isFailure ? .failed : .neutral,
                        actionTitle: "닫기",
                        onAction: { self.localArchiveNotice = nil }
                    )
                    .accessibilityIdentifier("project-archive-worktree-notice")
                }
                let hasActiveSessionFilter = !sessionQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                let unsortedRegular = projection.items.filter { !$0.needsYou && !$0.isRunning }
                let regularItems: [PrioritizedProjectSession] = {
                    let pinned = unsortedRegular.filter { ConversationPinOrdering.isActivePinned($0.session) }
                        .sorted { ConversationPinOrdering.pinnedBefore($0.session, $1.session) }
                    let rest = unsortedRegular.filter { !ConversationPinOrdering.isActivePinned($0.session) }
                    return pinned + rest
                }()
                if project.sessions.isEmpty && !hasActiveSessionFilter {
                    NaraNote(message: "아직 시작된 대화나 작업이 없어요.", tone: .neutral)
                }
                if !regularItems.isEmpty {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        Text("일반 대화")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                            .accessibilityAddTraits(.isHeader)
                        ForEach(regularItems) { entry in
                            NaraRow(
                                title: ProjectSessionProjection.displayTitle(for: entry.session),
                                subtitle: entry.project.name,
                                trailingText: nil,
                                state: entry.session.statusTone == .done ? .done : .normal,
                                action: { open?(entry.session, entry.project) }
                            ) {
                                ZStack(alignment: .topTrailing) {
                                    Image(systemName: entry.session.isPinned ? "pin.fill" : "bubble.left")
                                        .foregroundStyle(entry.session.isPinned ? palette.fg : palette.fg3)
                                    if entry.isUnread {
                                        Circle()
                                            .fill(palette.needs)
                                            .frame(width: AgentFlowSpace.u2, height: AgentFlowSpace.u2)
                                            .accessibilityLabel("안 읽음")
                                    }
                                }
                            }
                            .accessibilityIdentifier("project-regular-session-\(entry.session.id)")
                            .contextMenu {
                                if connection.state.canEditWorkspace && !entry.session.isArchived {
                                    Button(entry.session.isPinned ? "고정 해제" : "고정") {
                                        ConversationPinActions.toggle(
                                            session: entry.session,
                                            projects: store,
                                            connection: connection,
                                            onError: { pinErrorMessage = $0 }
                                        )
                                    }
                                    .accessibilityIdentifier("conversation-pin-toggle-\(entry.session.id)")
                                }
                            }
                            SessionActions(
                                session: entry.session,
                                connection: connection,
                                onArchiveNotice: handleArchiveNotice
                            ) {
                                store.send(.load)
                            }
                        }
                    }
                }
                HarnessProgressSectionView(connection: connection, projectId: project.id)
                    .id("\(DirectoryScope(connection.state).hashValue)-\(project.id)")
            case .tasks:
                SectionHeading(text: UserFacingCopy.projectWorkPrSectionTitle)
            case .archive:
                ArchivedSessions(project: project, store: store, connection: connection)
            case .environment:
                let autonomyLabel = UserFacingCopy.sessionAutonomyLabelKo(project.autonomy) ?? (project.autonomy ?? "기본값")
                KeyValueCard(rows: [
                    ("제공자", project.defaultProvider.map { providers.name(for: $0) } ?? "작업 공간 기본값"),
                    ("모델", project.defaultModel ?? "작업 공간 기본값"),
                    ("추론 강도", project.defaultEffort ?? "기본값"),
                    ("권한", autonomyLabel)
                ])
                if let autonomyDescription = UserFacingCopy.sessionAutonomyDescriptionKo(project.autonomy) {
                    Text(autonomyDescription)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                }
                Text("변경한 기본값은 새 세션에만 적용됩니다. 실행 권한은 서버가 결정합니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                Button("프로젝트 환경 편집") {
                    guard sheetCoordinator?.presentSheet(id: "project-environment-\(project.id)") ?? true else { return }
                    editingEnvironment = true
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(!connection.state.canEditWorkspace)
            case .github:
                KeyValueCard(rows: [("저장소", project.githubRepository ?? "연결 정보 없음"), ("브랜치", project.defaultBranch ?? "정보 없음")])
                if let isGitRepo = project.isGitRepo {
                    Text(isGitRepo ? "Git 저장소입니다." : "Git 저장소가 아닙니다.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                }
                if project.githubRepository == nil {
                    NaraNote(message: "원격 저장소 연결은 컴퓨터에서 설정해요.", tone: .neutral)
                }
                Button("Git 저장소 여부 다시 확인") { refreshGit(disconnect: false) }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(!connection.state.canEditWorkspace || action.busy)
                if project.githubRepository != nil {
                    Button("GitHub 연결 해제") { disconnecting = true }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .disabled(!connection.state.canEditWorkspace || action.busy)
                        .alert("\(project.name)의 GitHub 연결을 해제할까요?", isPresented: $disconnecting) {
                            Button("연결 해제") { refreshGit(disconnect: true) }
                            Button("취소", role: .cancel) {}
                        }
                }
            case .pm:
                if let session = project.visibleManager(fallback: pm) {
                    KeyValueCard(rows: [("담당 PM", session.title), ("제공자", session.provider.map { providers.name(for: $0) } ?? "정보 없음"), ("모델", session.model ?? "정보 없음"), ("상태", session.statusLabelKo)])
                    Button("담당 PM과 대화 열기") { open?(session, project) }
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                } else {
                    NaraNote(message: "연결된 PM 대화가 없어요.", tone: .neutral)
                    Button("담당 PM 대화 준비", action: resolvePM)
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                        .disabled(resolving || !connection.state.canEditWorkspace || context.estopActive)
                }
            case .vision:
                ProjectVision(project: project, connection: connection)
            }
        }
        .alert("프로젝트 이름 변경", isPresented: $editingName) {
            TextField("프로젝트 이름", text: $name)
            Button("취소", role: .cancel) {}
            Button("저장") { change(.name(name.trimmingCharacters(in: .whitespacesAndNewlines))) }
                .disabled(name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        .sheet(
            isPresented: $editingEnvironment,
            onDismiss: { sheetCoordinator?.dismissSheet(id: "project-environment-\(project.id)") }
        ) {
            EnvironmentEditor(project: project, store: store, connection: connection)
                .onDisappear { sheetCoordinator?.dismissSheet(id: "project-environment-\(project.id)") }
        }
        .onChange(of: sessionQuery) { _, _ in
            if projection.needsYou.count <= ProjectSessionProjection.priorityGroupLimit {
                needsYouExpanded = false
            }
            if projection.running.count <= ProjectSessionProjection.priorityGroupLimit {
                runningExpanded = false
            }
        }
        .onAppear {
            if ProjectPage.tools.contains(page) {
                managing = true
            }
            enforceGeneralProjectPageBoundary()
        }
        .onChange(of: page) { _, _ in
            enforceGeneralProjectPageBoundary()
        }
        .onChange(of: project.projectMode) { _, _ in
            enforceGeneralProjectPageBoundary()
        }
        .onChange(of: project.id) { _, _ in
            localArchiveNotice = nil
            generalTabRedirectNotice = nil
            enforceGeneralProjectPageBoundary()
        }
        .onChange(of: DirectoryScope(connection.state)) { _, _ in
            localArchiveNotice = nil
            generalTabRedirectNotice = nil
        }
    }

    private func pendingCount(_ title: String) -> some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text(title).font(AgentFlowFont.ui).foregroundStyle(palette.fg3)
            Text("—").font(AgentFlowFont.display).foregroundStyle(palette.fg)
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(title)
        .accessibilityValue("미확인")
    }

    @ViewBuilder private var projectActions: some View {
        if !project.path.isEmpty {
            Text(project.path)
                .font(AgentFlowFont.monoXxs)
                .foregroundStyle(AgentFlowPalette.resolved(for: scheme).fg3)
                .textSelection(.enabled)
        }
        HStack {
            Button { change(.pinned(project.pinned != true)) } label: {
                Label(project.pinned == true ? "고정 해제" : "고정", systemImage: project.pinned == true ? "pin.slash" : "pin")
            }
            .accessibilityIdentifier("project-pin-button")
            Spacer()
            Button("이름 변경") { name = project.name; editingName = true }
                .accessibilityIdentifier("project-rename-button")
        }
        .frame(minHeight: AgentFlowComponentSize.controlMd)
        .disabled(!connection.state.canEditWorkspace || action.busy)
        let summaryRows: [(String, String)] = project.isGeneralProject
            ? [("대화", "\(project.sessions.count)개"), ("확인 필요", "\(project.needsYouCount)개")]
            : [("대화", "\(project.sessions.count)개"), ("확인 필요", "\(project.needsYouCount)개"), ("기본 브랜치", project.defaultBranch ?? "정보 없음")]
        KeyValueCard(rows: summaryRows)
        ProjectWorkspaceTools(project: project, connection: connection, projectsStore: store)
            .id(project.id)
            .id(HostDraftScope(connection.state))
        if store.state.serverCapabilities.supportsProjectsMaterials {
            NaraRow(
                title: "최근 자료 보기",
                subtitle: "허용된 프로젝트 폴더의 최근 문서·메모 미리보기",
                action: {
                    guard sheetCoordinator?.presentSheet(id: "project-materials-\(project.id)") ?? true else { return }
                    browsingMaterials = true
                }
            ) {
                Image(systemName: "doc.text")
                    .foregroundStyle(AgentFlowPalette.resolved(for: scheme).fg3)
            }
            .accessibilityIdentifier("project-overview-materials-button")
            #if os(iOS)
            .fullScreenCover(
                isPresented: $browsingMaterials,
                onDismiss: { sheetCoordinator?.dismissSheet(id: "project-materials-\(project.id)") }
            ) {
                ProjectMaterialsBrowserSheet(
                    projectId: project.id,
                    projectName: project.name,
                    projects: store,
                    canAttachForSend: store.state.serverCapabilities.supportsMaterialRefGuard
                        && connection.state.canEditWorkspace,
                    onAttachMaterial: onAttachMaterialToHome.map { handler in
                        { draft in
                            handler(project, draft)
                        }
                    }
                )
                .onDisappear { sheetCoordinator?.dismissSheet(id: "project-materials-\(project.id)") }
            }
            #else
            .sheet(
                isPresented: $browsingMaterials,
                onDismiss: { sheetCoordinator?.dismissSheet(id: "project-materials-\(project.id)") }
            ) {
                ProjectMaterialsBrowserSheet(
                    projectId: project.id,
                    projectName: project.name,
                    projects: store,
                    canAttachForSend: store.state.serverCapabilities.supportsMaterialRefGuard
                        && connection.state.canEditWorkspace,
                    onAttachMaterial: onAttachMaterialToHome.map { handler in
                        { draft in
                            handler(project, draft)
                        }
                    }
                )
                .onDisappear { sheetCoordinator?.dismissSheet(id: "project-materials-\(project.id)") }
            }
            #endif
        }
    }

    private func change(_ change: WorkspaceClient.ProjectChange) {
        let id = project.id
        action.run(connection) { try await $0.update(id, change: change) } success: { store.send(.load) }
    }

    private func refreshGit(disconnect: Bool) {
        let id = project.id
        action.run(connection) { try await $0.refreshGit(id, disconnect: disconnect) } success: { store.send(.load) }
    }

    private func resolvePM() {
        guard !resolving, connection.state.canEditWorkspace, let client = connection.state.workspace else { return }
        resolving = true
        let request = WorkspaceRequest(connection.state)
        action.failure = nil
        Task {
            defer { resolving = false }
            do {
                let result = try await client.ensurePM(project.id)
                guard request.accepts(connection) else { return }
                pm = result
                store.send(.load)
            } catch {
                guard request.accepts(connection, error: error) else { return }
                action.failure = (error as? DomainError)?.userFacingMessageKo ?? "PM 대화를 준비할 수 없습니다."
            }
        }
    }
}

struct SessionArchiveNotice: Sendable, Equatable {
    let message: String
    let isFailure: Bool
    var customTitle: String? = nil

    var titleKo: String {
        if let customTitle, !customTitle.isEmpty { return customTitle }
        return isFailure ? "작업 폴더 정리 실패" : "보관 결과"
    }
}

enum SessionArchiveOutcomeHandler {
    static func handle(
        _ outcome: SessionArchiveOutcome,
        onArchiveNotice: (SessionArchiveNotice) -> Void,
        reload: () -> Void
    ) {
        if let noticeText = outcome.worktree.noticeKo {
            onArchiveNotice(SessionArchiveNotice(message: noticeText, isFailure: outcome.worktree.isFailure))
        }
        reload()
    }
}

struct SessionActions: View {
    let session: ProjectSessionSummary
    let connection: ConnectionStore
    var onArchiveNotice: ((SessionArchiveNotice) -> Void)? = nil
    let reload: @MainActor @Sendable () -> Void
    @State private var action = WorkspaceAction()
    @State private var title = ""
    @State private var renaming = false
    @State private var confirming = false
    @State private var archiveNotice: SessionArchiveNotice?
    @State private var archivedLocally = false

    var body: some View {
        let effectivelyArchived = session.isArchived || archivedLocally
        if connection.state.canEditWorkspace {
            HStack {
                if !effectivelyArchived {
                    Button("이름 변경") { title = session.title; renaming = true }
                        .accessibilityIdentifier("session-rename-\(session.id)")
                        .alert("대화 이름 변경", isPresented: $renaming) {
                            TextField("대화 이름", text: $title)
                            Button("취소", role: .cancel) {}
                            Button("저장") {
                                let name = title.trimmingCharacters(in: .whitespacesAndNewlines)
                                action.run(connection, operation: { [session] in try await $0.rename(session, title: name) }, success: reload)
                            }.disabled(title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        }
                }
                Spacer()
                if action.busy { ProgressView() }
                if effectivelyArchived && session.isArchived {
                    Button("복원") { archive(false) }
                        .accessibilityIdentifier("session-restore-\(session.id)")
                } else if !effectivelyArchived {
                    Button("보관") { confirming = true }
                        .accessibilityIdentifier("session-archive-\(session.id)")
                        .alert("‘\(session.title)’ 대화를 보관할까요?", isPresented: $confirming) {
                            Button("보관") { archive(true) }
                            Button("취소", role: .cancel) {}
                        } message: {
                            Text("실행 중인 작업은 중단되며, 전용 작업 폴더가 삭제될 수 있습니다. 대화를 복원해도 작업 폴더는 복구되지 않습니다.")
                        }
                }
            }
            .frame(minHeight: AgentFlowComponentSize.controlMd)
            .disabled(action.busy)
            if let archiveNotice {
                NaraNote(
                    message: archiveNotice.titleKo,
                    reason: archiveNotice.message,
                    tone: archiveNotice.isFailure ? .failed : .neutral,
                    actionTitle: "닫기",
                    onAction: { self.archiveNotice = nil }
                )
                .accessibilityIdentifier("session-archive-worktree-notice")
            }
            if let failure = action.failure {
                NaraNote(message: "대화를 확인하세요", reason: failure, tone: .failed)
            }
        }
    }

    private func archive(_ value: Bool) {
        archiveNotice = nil
        let capturedScope = DirectoryScope(connection.state)
        let targetSession = session
        action.runResult(connection, operation: { [targetSession] client in
            let outcome = try await client.setArchivedOutcome(value, session: targetSession)
            if value {
                return (outcome, Optional<[QueuedSessionMessage]>.none)
            }
            do {
                let queued = try await client.fetchSessionQueuedMessages(sessionId: targetSession.id)
                return (outcome, Optional(queued))
            } catch DomainError.unauthorized {
                throw DomainError.unauthorized
            } catch {
                return (outcome, Optional<[QueuedSessionMessage]>.none)
            }
        }, success: { result in
            guard capturedScope == DirectoryScope(connection.state) else { return }
            let (outcome, queued) = result
            if value {
                archivedLocally = true
                SessionArchiveOutcomeHandler.handle(
                    outcome,
                    onArchiveNotice: { notice in
                        if let onArchiveNotice {
                            onArchiveNotice(notice)
                        } else {
                            archiveNotice = notice
                        }
                    },
                    reload: reload
                )
            } else {
                let banner = QueuedMessageUnarchiveNotice.archiveBannerKo(
                    sessionTitle: targetSession.title,
                    messages: queued
                )
                let notice = SessionArchiveNotice(message: banner, isFailure: false, customTitle: "보관 해제")
                if let onArchiveNotice {
                    onArchiveNotice(notice)
                } else {
                    archiveNotice = notice
                }
                reload()
            }
        })
    }
}

private struct ArchivedSessions: View {
    let project: ProjectSummary
    let store: ProjectsStore
    let connection: ConnectionStore
    @State private var sessions: [ProjectSessionSummary]?
    @State private var revision = 0
    @State private var failure: String?
    @State private var archiveNotice: SessionArchiveNotice?

    var body: some View {
        VStack(alignment: .leading) {
            if let archiveNotice {
                NaraNote(
                    message: archiveNotice.titleKo,
                    reason: archiveNotice.message,
                    tone: archiveNotice.isFailure ? .failed : .neutral,
                    actionTitle: "닫기",
                    onAction: { self.archiveNotice = nil }
                )
                .accessibilityIdentifier("archived-sessions-worktree-notice")
            }
            if let failure {
                EmptyStateCard(title: "보관함을 불러오지 못했습니다", detail: failure, actionTitle: "다시 불러오기") { revision += 1 }
            } else if let sessions {
                if sessions.isEmpty { Text("보관한 대화가 없습니다.") }
                ForEach(sessions) { session in
                    Text(session.title).font(.headline)
                    SessionActions(
                        session: session,
                        connection: connection,
                        onArchiveNotice: { archiveNotice = $0 }
                    ) { revision += 1; store.send(.load) }
                    Divider()
                }
            } else { ProgressView("보관함 불러오는 중") }
        }
        .task(id: WorkspaceRequest(connection.state, revision: revision)) {
            let request = WorkspaceRequest(connection.state)
            failure = nil
            sessions = nil
            do {
                guard let client = connection.state.workspace else { throw DomainError.noActiveProfile }
                let rows = try await client.archivedSessions(projectId: project.id)
                if request.accepts(connection) { sessions = rows }
            } catch {
                guard request.accepts(connection, error: error) else { return }
                failure = (error as? DomainError)?.userFacingMessageKo ?? "연결 상태를 확인하세요."
            }
        }
    }
}

private struct ProjectVision: View {
    let project: ProjectSummary
    let connection: ConnectionStore
    @State private var original: String?
    @State private var text = ""
    @State private var revision = 0
    @State private var action = WorkspaceAction()
    @FocusState private var editorFocused: Bool

    var body: some View {
        let isInputLocked = action.busy || !connection.state.canEditWorkspace
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if let failure = action.failure { RefusalNoticeBanner(title: "비전을 확인하세요", detail: failure) }
            if let original {
                HStack {
                    Button("되돌리기") {
                        editorFocused = false
                        text = original
                    }.disabled(action.busy || text == original)
                    Spacer()
                    Button(action.busy ? "저장 중…" : "저장") {
                        editorFocused = false
                        let draft = text
                        let id = project.id
                        action.run(connection) { client in
                            try await client.saveVision(id, original: original, draft: draft)
                        } success: { self.original = draft }
                    }
                    .disabled(isInputLocked || text == original)
                    .accessibilityIdentifier("project-vision-save")
                }
                TextEditor(text: SafeTextInput.binding($text, isLocked: isInputLocked))
                    .frame(minHeight: 200)
                    .focused($editorFocused)
                    .safeTextInputLocked(isInputLocked, isFocused: editorFocused) {
                        editorFocused = false
                    }
                    .accessibilityLabel("프로젝트 비전")
                    .accessibilityIdentifier("project-vision-editor")
            } else if action.failure == nil { ProgressView() }
            if action.failure != nil { Button("다시 불러오기") { revision += 1 } }
        }
        .task(id: WorkspaceRequest(connection.state, revision: revision)) {
            let request = WorkspaceRequest(connection.state)
            action.failure = nil
            do {
                guard let client = connection.state.workspace else { throw DomainError.noActiveProfile }
                let value = try await client.vision(project.id)
                guard request.accepts(connection) else { return }
                text = value
                original = value
            } catch {
                guard request.accepts(connection, error: error) else { return }
                action.failure = (error as? DomainError)?.userFacingMessageKo ?? "연결 상태를 확인하세요."
            }
        }
    }
}

private struct EnvironmentEditor: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dismiss) private var dismiss
    @Environment(\.providerDirectory) private var providers
    let project: ProjectSummary
    let store: ProjectsStore
    let connection: ConnectionStore
    @State private var models: [ComposerModel] = []
    @State private var model: ComposerModel?
    @State private var effort: String?
    @State private var action = WorkspaceAction()
    @State private var loading = true
    @State private var reset = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        NaraSheet(
            title: "프로젝트 환경 편집",
            onClose: { if !action.busy { dismiss() } },
            footerTitle: "저장",
            isFooterDisabled: !connection.state.canEditWorkspace || action.busy || (!reset && model == nil),
            onFooterAction: {
                let id = project.id
                let choice = reset ? nil : model
                let change = WorkspaceClient.ProjectChange.defaults(provider: choice?.provider, model: choice?.model, effort: reset ? nil : effort)
                action.run(connection) { try await $0.update(id, change: change) } success: { store.send(.load); dismiss() }
            }
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                NaraForm(saveTitle: nil) {
                    NaraFormRow(label: project.name) {
                        Text("\(project.defaultProvider.map { providers.name(for: $0) } ?? "기본 제공자") · \(project.defaultModel ?? "기본 모델")")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                    NaraFormRow(label: "작업 공간 기본값 사용") {
                        Toggle("작업 공간 기본값 사용", isOn: $reset)
                            .labelsHidden()
                    }
                    if !reset {
                        if loading {
                            ProgressView()
                                .frame(maxWidth: .infinity, alignment: .leading)
                        } else if models.isEmpty {
                            Text("이 프로젝트 대화에서 사용할 수 있는 모델 목록이 없습니다.")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                        } else {
                            NaraFormRow(label: "모델") {
                                Picker("모델", selection: $model) {
                                    Text("모델 선택").tag(Optional<ComposerModel>.none)
                                    ForEach(models, id: \.self) { item in
                                        let providerName = ComposerModelFormatters.providerDisplayName(item.provider, providerLabel: item.providerLabel, providers: providers)
                                        let modelTitle = ComposerModelFormatters.displayModelTitle(item, provider: item.provider, providerName: providerName)
                                        Text("\(providerName) · \(modelTitle)").tag(Optional(item))
                                    }
                                }
                                .onChange(of: model) { _, _ in effort = nil }
                            }
                            if let model, !model.efforts.isEmpty {
                                NaraFormRow(label: "추론 강도") {
                                    Picker("추론 강도", selection: $effort) {
                                        Text("기본값").tag(Optional<String>.none)
                                        ForEach(model.efforts, id: \.self) { Text($0).tag(Optional($0)) }
                                    }
                                }
                            }
                        }
                    }
                }
                .disabled(action.busy)
                if let failure = action.failure {
                    NaraNote(message: "환경 설정을 확인하세요", reason: failure, tone: .failed)
                }
            }
        }
        .interactiveDismissDisabled(action.busy)
        .task(id: WorkspaceRequest(connection.state)) {
            let request = WorkspaceRequest(connection.state)
            defer { if request.accepts(connection) { loading = false } }
            guard let session = project.sessions.first, let client = connection.state.workspace else { return }
            do {
                let available = try await client.models(session.id)
                guard request.accepts(connection) else { return }
                var seen = Set<[String]>()
                models = available.filter { seen.insert([$0.provider, $0.model]).inserted }
            } catch {
                guard request.accepts(connection, error: error) else { return }
                action.failure = (error as? DomainError)?.userFacingMessageKo ?? "모델을 불러올 수 없습니다."
            }
        }
    }
}
