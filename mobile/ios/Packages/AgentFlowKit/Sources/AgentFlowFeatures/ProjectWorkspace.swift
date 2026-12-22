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

    var tab: Self {
        Self.tabs.contains(self) ? self : .overview
    }
}

extension ProjectSummary {
    func visibleManager(fallback: ProjectSessionSummary?) -> ProjectSessionSummary? {
        func belongs(_ item: ProjectSessionSummary) -> Bool {
            item.projectId == id && item.role == "pm" && !item.isArchived
        }
        return sessions.first(where: belongs) ?? fallback.flatMap { belongs($0) ? $0 : nil }
    }
}

struct ProjectWorkspace: View {
    @Environment(\.colorScheme) private var scheme
    let project: ProjectSummary
    let store: ProjectsStore
    let connection: ConnectionStore
    let open: ((ProjectSessionSummary, ProjectSummary) -> Void)?
    var onAttachMaterialToHome: ((ProjectSummary, AttachedMaterialDraft) -> Void)? = nil
    let onNewSession: ((ProjectSummary) -> Void)?
    @Binding var page: ProjectPage
    @State private var action = WorkspaceAction()
    @State private var managing = false
    @State private var name = ""
    @State private var editingName = false
    @State private var disconnecting = false
    @State private var editingEnvironment = false
    @State private var browsingMaterials = false
    @State private var pm: ProjectSessionSummary?
    @State private var resolving = false

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            AgentFlowSegmentedTabs(ProjectPage.tabs, selected: page.tab, label: \.rawValue, identifier: { "project-\($0)" }) { item in
                page = item
                managing = false
            }
            if page == .overview {
                HStack(spacing: AgentFlowSpace.u3) {
                    pendingCount("열린 이슈")
                    pendingCount("열린 PR")
                }
            }
            if page.tab == .overview {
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
                    .foregroundStyle(AgentFlowPalette.resolved(for: scheme).fg2)
                    .frame(minHeight: AgentFlowComponentSize.composerButton)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("project-manage")
                .accessibilityValue(managing ? "펼침" : "접힘")
                if managing {
                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                        ForEach(ProjectPage.tools, id: \.self) { item in
                            FilterChip(title: item.rawValue, isSelected: page == item) { page = item }
                                .accessibilityIdentifier("project-\(item)")
                        }
                    }
                    if page == .overview {
                        projectActions
                    } else {
                        SectionHeading(text: page.rawValue)
                    }
                }
            }
            if !connection.state.canEditWorkspace {
                Text("연결 상태나 권한 때문에 지금은 변경할 수 없습니다.").font(.footnote)
            }
            if action.busy || resolving { ProgressView() }
            if let failure = action.failure { RefusalNoticeBanner(title: "프로젝트를 확인하세요", detail: failure) { action.failure = nil } }
            switch page {
            case .overview:
                if let onNewSession {
                    Button {
                        onNewSession(project)
                    } label: {
                        Label("새 대화 시작", systemImage: "square.and.pencil")
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .accessibilityIdentifier("project-new-session-button")
                }
                SectionHeading(text: "최근 대화")
                HarnessProgressSectionView(connection: connection, projectId: project.id)
                    .id("\(DirectoryScope(connection.state).hashValue)-\(project.id)")
            case .tasks:
                SectionHeading(text: UserFacingCopy.projectWorkPrSectionTitle)
            case .archive:
                ArchivedSessions(project: project, store: store, connection: connection, open: open)
            case .environment:
                KeyValueCard(rows: [
                    ("제공자", project.defaultProvider ?? "작업 공간 기본값"),
                    ("모델", project.defaultModel ?? "작업 공간 기본값"),
                    ("추론 강도", project.defaultEffort ?? "기본값"),
                    ("권한", project.autonomy ?? "기본값")
                ])
                Text("변경한 기본값은 새 세션에만 적용됩니다. 실행 권한은 서버가 결정합니다.").font(.footnote)
                Button("프로젝트 환경 편집") { editingEnvironment = true }
                    .disabled(!connection.state.canEditWorkspace)
            case .github:
                KeyValueCard(rows: [("저장소", project.githubRepository ?? "연결 정보 없음"), ("브랜치", project.defaultBranch ?? "정보 없음")])
                if let isGitRepo = project.isGitRepo {
                    Text(isGitRepo ? "Git 저장소입니다." : "Git 저장소가 아닙니다.")
                }
                if project.githubRepository == nil {
                    Text("원격 저장소 연결은 데스크톱에서 설정하세요.").font(.footnote)
                }
                Button("Git 저장소 여부 다시 확인") { refreshGit(disconnect: false) }
                    .disabled(!connection.state.canEditWorkspace || action.busy)
                if project.githubRepository != nil {
                    Button("GitHub 연결 해제", role: .destructive) { disconnecting = true }
                        .disabled(!connection.state.canEditWorkspace || action.busy)
                        .alert("\(project.name)의 GitHub 연결을 해제할까요?", isPresented: $disconnecting) {
                            Button("연결 해제", role: .destructive) { refreshGit(disconnect: true) }
                            Button("취소", role: .cancel) {}
                        }
                }
            case .pm:
                if let session = project.visibleManager(fallback: pm) {
                    KeyValueCard(rows: [("담당 PM", session.title), ("제공자", session.provider.map { ComposerModelFormatters.providerDisplayName($0) } ?? "정보 없음"), ("모델", session.model ?? "정보 없음"), ("상태", session.statusLabelKo)])
                    Button("담당 PM과 대화 열기") { open?(session, project) }
                } else {
                    Text("연결된 PM 대화가 없습니다.")
                    Button("담당 PM 대화 준비", action: resolvePM).disabled(resolving || !connection.state.canEditWorkspace)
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
        .sheet(isPresented: $editingEnvironment) { EnvironmentEditor(project: project, store: store, connection: connection) }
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
            Spacer()
            Button("이름 변경") { name = project.name; editingName = true }
        }
        .frame(minHeight: 44)
        .disabled(!connection.state.canEditWorkspace || action.busy)
        KeyValueCard(rows: [("대화", "\(project.sessions.count)개"), ("확인 필요", "\(project.needsYouCount)개"), ("기본 브랜치", project.defaultBranch ?? "정보 없음")])
        ProjectWorkspaceTools(project: project, connection: connection)
            .id(project.id)
            .id(DirectoryScope(connection.state))
        if store.state.serverCapabilities.supportsProjectsMaterials {
            Button {
                browsingMaterials = true
            } label: {
                NavRowLabel(
                    title: "최근 자료 보기",
                    subtitle: "허용된 프로젝트 폴더의 최근 문서·메모 미리보기"
                )
                .agentFlowCard()
            }
            .buttonStyle(TactileCardButtonStyle())
            .accessibilityIdentifier("project-overview-materials-button")
            .sheet(isPresented: $browsingMaterials) {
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
            }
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

enum SessionArchiveOutcomeHandler {
    static func handle(
        _ outcome: SessionArchiveOutcome,
        tasksNote: String? = nil,
        onNotice: (String) -> Void,
        reload: () -> Void
    ) {
        let notices = [tasksNote.map { "대화를 보관했어요. \($0)" }, worktreeNotice(outcome.worktree)].compactMap { $0 }
        if !notices.isEmpty { onNotice(notices.joined(separator: "\n")) }
        reload()
    }

    private static func worktreeNotice(_ worktree: SessionWorktreeOutcome) -> String? {
        guard worktree.status.requiresNotice else { return nil }
        let trimmedMessage = worktree.message?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let trimmedMessage, !trimmedMessage.isEmpty { return trimmedMessage }
        if let reason = worktree.reason, !reason.isEmpty { return "\(worktree.status.localizedLabelKo) (\(reason))" }
        return worktree.status.localizedLabelKo
    }
}

struct SessionActions: View {
    let session: ProjectSessionSummary
    let connection: ConnectionStore
    var onArchiveNotice: ((String) -> Void)? = nil
    var onRestored: ((ProjectSessionSummary) -> Void)? = nil
    let reload: @MainActor @Sendable () -> Void
    @State private var archiving = SessionArchiving()
    @State private var title = ""
    @State private var renaming = false
    @State private var confirming = false
    @State private var archiveNotice: String?
    @State private var archivedLocally = false

    private var action: WorkspaceAction { archiving.action }

    var body: some View {
        let effectivelyArchived = session.isArchived || archivedLocally
        if connection.state.canEditWorkspace {
            HStack {
                if !effectivelyArchived {
                    Button("이름 변경") { title = session.title; renaming = true }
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
                    Button("보관 해제") { restore() }
                        .accessibilityIdentifier("archived-restore-\(session.id)")
                } else if !effectivelyArchived {
                    Button("보관") { confirming = true }
                        .disabled(session.isActiveTurn)
                        .alert("‘\(session.title)’ 대화를 보관할까요?", isPresented: $confirming) {
                            Button("보관", role: .destructive) { archive(nil) }
                            Button("취소", role: .cancel) {}
                        } message: {
                            Text("하던 답변은 멈추며, 전용 작업 폴더가 삭제될 수 있습니다. 보관을 해제해도 작업 폴더는 돌아오지 않습니다.")
                        }
                }
            }
            .frame(minHeight: 44)
            .disabled(action.busy)
            .sheet(item: $archiving.prompt) { prompt in
                ArchiveTasksSheet(
                    prompt: prompt, busy: action.busy, failure: action.failure,
                    choose: archive, close: { archiving.prompt = nil }
                )
            }
            if let archiveNotice {
                InlineNotice(tone: .needs, icon: "folder", title: "보관 결과", detail: archiveNotice)
            }
            if let failure = action.failure { RefusalNoticeBanner(title: "대화를 확인하세요", detail: failure) }
        }
    }

    private func restore() {
        archiveNotice = nil
        action.runResult(connection, operation: { [session] in
            try await $0.setArchivedOutcome(false, session: session)
        }, success: {
            finish($0, tasksNote: nil)
            onRestored?(session)
        })
    }

    private func archive(_ choice: OpenTasksChoice?) {
        archiveNotice = nil
        archiving.archive(session, choice: choice, connection: connection) { outcome, tasksNote in
            archivedLocally = true
            finish(outcome, tasksNote: tasksNote)
        }
    }

    private func finish(_ outcome: SessionArchiveOutcome, tasksNote: String?) {
        SessionArchiveOutcomeHandler.handle(
            outcome,
            tasksNote: tasksNote,
            onNotice: { message in
                if let onArchiveNotice {
                    onArchiveNotice(message)
                } else {
                    archiveNotice = message
                }
            },
            reload: reload
        )
    }
}

struct ArchivedSessions: View {
    let project: ProjectSummary
    let store: ProjectsStore
    let connection: ConnectionStore
    let open: ((ProjectSessionSummary, ProjectSummary) -> Void)?
    @State private var sessions: [ProjectSessionSummary]?
    @State private var revision = 0
    @State private var failure: String?
    @State private var archiveNotice: String?
    @State private var restored: String?

    var body: some View {
        VStack(alignment: .leading) {
            if let restored {
                InlineNotice(tone: .done, icon: "tray.and.arrow.up", title: "보관을 해제했어요", detail: "\(restored) 대화를 되돌렸어요. 대화 목록에서 열 수 있어요.")
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("archived-restored")
            }
            if let archiveNotice {
                InlineNotice(tone: .needs, icon: "folder", title: "보관 결과", detail: archiveNotice)
            }
            if let failure {
                EmptyStateCard(title: "보관함을 불러오지 못했습니다", detail: failure, actionTitle: "다시 불러오기") { revision += 1 }
            } else if let sessions {
                if sessions.isEmpty { Text("보관한 대화가 없습니다.") }
                ForEach(sessions) { session in
                    Text(session.title).font(.headline)
                    if let open {
                        Button("열기") { open(session, project) }
                            .frame(minHeight: 44)
                            .accessibilityIdentifier("archived-open-\(session.id)")
                    }
                    SessionActions(
                        session: session,
                        connection: connection,
                        onArchiveNotice: { archiveNotice = $0 },
                        onRestored: { restored = $0.title }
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

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if let failure = action.failure { RefusalNoticeBanner(title: "비전을 확인하세요", detail: failure) }
            if let original {
                HStack {
                    Button("되돌리기") { text = original }.disabled(action.busy || text == original)
                    Spacer()
                    Button("저장") {
                        let draft = text
                        let id = project.id
                        action.run(connection) { client in
                            try await client.saveVision(id, original: original, draft: draft)
                        } success: { self.original = draft }
                    }
                    .disabled(action.busy || text == original || !connection.state.canEditWorkspace)
                    .accessibilityIdentifier("project-vision-save")
                }
                TextEditor(text: $text).frame(minHeight: 200).accessibilityLabel("프로젝트 비전")
                    .accessibilityIdentifier("project-vision-editor")
                    .disabled(action.busy || !connection.state.canEditWorkspace)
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
    @Environment(\.dismiss) private var dismiss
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
        NavigationStack {
            Form {
                Section("새 세션 기본값") {
                    Text(project.name)
                    Text("현재: \(project.defaultProvider ?? "기본 제공자") · \(project.defaultModel ?? "기본 모델")")
                    Toggle("작업 공간 기본값 사용", isOn: $reset)
                    if !reset {
                        if loading { ProgressView() }
                        else if models.isEmpty { Text("이 프로젝트 대화에서 사용할 수 있는 모델 목록이 없습니다.") }
                        else {
                            Picker("모델", selection: $model) {
                                Text("모델 선택").tag(Optional<ComposerModel>.none)
                                ForEach(models, id: \.self) { item in
                                    Text("\(item.providerLabel ?? item.provider) · \(item.label)").tag(Optional(item))
                                }
                            }
                            .onChange(of: model) { _, _ in effort = nil }
                            if let model, !model.efforts.isEmpty {
                                Picker("추론 강도", selection: $effort) {
                                    Text("기본값").tag(Optional<String>.none)
                                    ForEach(model.efforts, id: \.self) { Text($0).tag(Optional($0)) }
                                }
                            }
                        }
                    }
                }
                if let failure = action.failure { RefusalNoticeBanner(title: "환경 설정을 확인하세요", detail: failure) }
            }
            .disabled(action.busy)
            .navigationTitle("프로젝트 환경 편집")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("취소") { dismiss() }.disabled(action.busy) }
                ToolbarItem(placement: .confirmationAction) {
                    Button("저장") {
                        let id = project.id
                        let choice = reset ? nil : model
                        let change = WorkspaceClient.ProjectChange.defaults(provider: choice?.provider, model: choice?.model, effort: reset ? nil : effort)
                        action.run(connection) { try await $0.update(id, change: change) } success: { store.send(.load); dismiss() }
                    }.disabled(!connection.state.canEditWorkspace || action.busy || (!reset && model == nil))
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
}
