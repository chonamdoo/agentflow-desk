import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

@MainActor @Observable
final class ProjectNotes {
    struct Editor: Equatable {
        let project: String
        let scope: HostDraftScope
        let generation: UUID
    }

    private var generation = UUID()
    private var scope: HostDraftScope?
    private var saved: [String: String] = [:]

    func select(_ next: HostDraftScope) {
        if let scope, HostDraftScope.preservesDraft(from: scope, to: next) {
            return
        }
        generation = UUID()
        saved.removeAll()
        scope = next
    }

    func select(_ next: DirectoryScope) {
        select(HostDraftScope(next))
    }

    func editor(for project: String, in source: HostDraftScope) -> Editor {
        Editor(project: project, scope: source, generation: generation)
    }

    func editor(for project: String, in source: DirectoryScope) -> Editor {
        editor(for: project, in: HostDraftScope(source))
    }

    func save(_ text: String, from editor: Editor) {
        guard editor.generation == generation else { return }
        save(text, for: editor.project, in: editor.scope)
    }

    func value(for project: String, in source: HostDraftScope) -> String {
        guard source == scope, source.profile != nil else { return "" }
        return saved[project] ?? ""
    }

    func value(for project: String, in source: DirectoryScope) -> String {
        value(for: project, in: HostDraftScope(source))
    }

    func save(_ text: String, for project: String, in source: HostDraftScope) {
        guard source == scope, source.profile != nil else { return }
        saved[project] = text.isEmpty ? nil : text
    }

    func save(_ text: String, for project: String, in source: DirectoryScope) {
        save(text, for: project, in: HostDraftScope(source))
    }
}

struct ProjectWorkspaceTools: View {
    let project: ProjectSummary
    let connection: ConnectionStore
    var projectsStore: ProjectsStore? = nil
    @Environment(ProjectNotes.self) private var notes
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    @State private var panel: Panel?
    @State private var openedPanelId: String?

    private enum Panel: Identifiable {
        case note(ProjectNotes.Editor, String)
        case inspection
        case skillApprovals
        var id: String {
            switch self {
            case .note: "project-tools-note"
            case .inspection: "project-tools-inspection"
            case .skillApprovals: "project-tools-skill-approvals"
            }
        }
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let scope = HostDraftScope(connection.state)
        let editor = notes.editor(for: project.id, in: scope)
        let note = notes.value(for: project.id, in: scope)
        VStack(spacing: AgentFlowSpace.u1) {
            NaraRow(
                title: "생각 정리",
                subtitle: note.isEmpty ? "이 프로젝트에서 잠시 사용할 메모" : "작성한 메모 이어서 보기",
                action: {
                    let target = Panel.note(editor, note)
                    if NaraSheetSlotHelper.acquire(id: target.id, coordinator: sheetCoordinator) {
                        openedPanelId = target.id
                        panel = target
                    }
                }
            ) {
                Image(systemName: "note.text")
                    .foregroundStyle(palette.fg2)
            }
            .accessibilityIdentifier("project-local-note")
            if !project.isGeneralProject {
                Divider().overlay(palette.line)
                NaraRow(
                    title: "Diff · PR",
                    subtitle: "대화별 Git 상태와 터미널 명령 수",
                    action: {
                        let target = Panel.inspection
                        if NaraSheetSlotHelper.acquire(id: target.id, coordinator: sheetCoordinator) {
                            openedPanelId = target.id
                            panel = target
                        }
                    }
                ) {
                    Image(systemName: "doc.text.magnifyingglass")
                        .foregroundStyle(palette.fg2)
                }
                .accessibilityIdentifier("project-session-inspection")
                Divider().overlay(palette.line)
                NaraRow(
                    title: "프로젝트 스킬 승인",
                    subtitle: "저장소 안 스킬의 출처 확인과 사용 승인",
                    action: {
                        let target = Panel.skillApprovals
                        if NaraSheetSlotHelper.acquire(id: target.id, coordinator: sheetCoordinator) {
                            openedPanelId = target.id
                            panel = target
                        }
                    }
                ) {
                    Image(systemName: "checkmark.seal")
                        .foregroundStyle(palette.fg2)
                }
                .accessibilityIdentifier("project-skill-approvals-row")
            }
        }
        .agentFlowCard()
        .onChange(of: editor) { _, _ in
            if let old = openedPanelId ?? panel?.id {
                NaraSheetSlotHelper.release(id: old, coordinator: sheetCoordinator)
            }
            openedPanelId = nil
            panel = nil
        }
        .onDisappear {
            if let old = openedPanelId ?? panel?.id {
                NaraSheetSlotHelper.release(id: old, coordinator: sheetCoordinator)
            }
            openedPanelId = nil
        }
        .sheet(
            item: Binding(
                get: {
                    if case .note = panel { return panel }
                    return nil
                },
                set: { next in
                    if next == nil, case .note = panel { panel = nil }
                }
            ),
            onDismiss: {
                if let old = openedPanelId {
                    NaraSheetSlotHelper.release(id: old, coordinator: sheetCoordinator)
                }
                openedPanelId = nil
            }
        ) { panel in
            if case let .note(opened, initial) = panel, opened == editor {
                ProjectScratchpad(
                    note: initial,
                    draft: initial,
                    isExpired: connection.state.requiresRepair,
                    connection: connection
                ) { text in
                    guard !connection.state.requiresRepair,
                          opened.scope == HostDraftScope(connection.state) else { return }
                    notes.save(text, from: opened)
                }
            }
        }
        .sheet(
            isPresented: Binding(
                get: {
                    if case .skillApprovals = panel { return true }
                    return false
                },
                set: { presented in
                    if !presented, case .skillApprovals = panel { panel = nil }
                }
            ),
            onDismiss: {
                if let old = openedPanelId {
                    NaraSheetSlotHelper.release(id: old, coordinator: sheetCoordinator)
                }
                openedPanelId = nil
            }
        ) {
            ProjectSkillApprovalSheet(
                project: project,
                connection: connection,
                onClose: { panel = nil }
            )
        }
        #if os(iOS)
        .fullScreenCover(
            isPresented: Binding(
                get: {
                    if case .inspection = panel { return true }
                    return false
                },
                set: { presented in
                    if !presented, case .inspection = panel { panel = nil }
                }
            ),
            onDismiss: {
                if let old = openedPanelId {
                    NaraSheetSlotHelper.release(id: old, coordinator: sheetCoordinator)
                }
                openedPanelId = nil
            }
        ) {
            ProjectSessionInspector(project: project, connection: connection, projectsStore: projectsStore)
        }
        #else
        .sheet(
            isPresented: Binding(
                get: {
                    if case .inspection = panel { return true }
                    return false
                },
                set: { presented in
                    if !presented, case .inspection = panel { panel = nil }
                }
            ),
            onDismiss: {
                if let old = openedPanelId {
                    NaraSheetSlotHelper.release(id: old, coordinator: sheetCoordinator)
                }
                openedPanelId = nil
            }
        ) {
            ProjectSessionInspector(project: project, connection: connection, projectsStore: projectsStore)
        }
        #endif
    }
}

private enum PromoteLoadState: Equatable {
    case loading
    case ready(capabilities: PhaseBServerCapabilities, sessions: [ProjectSessionSummary])
    case failed(String)
}

private enum CheckpointsLoadState: Equatable {
    case loading
    case ready([SessionCheckpoint])
    case failed(String)
}

private struct InspectorNotice: Equatable {
    let title: String
    let message: String
    let isFailure: Bool
}

private struct ProjectScratchpad: View {
    let note: String
    @State var draft: String
    let isExpired: Bool
    let connection: ConnectionStore
    let save: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme
    @State private var selectedSessionId: String?
    @State private var loadState: PromoteLoadState = .loading
    @State private var activePromoteTarget: SessionPromoteTarget?
    @State private var promoteGeneration = 0
    @State private var lastPromoteProfileKey: String?
    @State private var promoteNoticeTitle: String?
    @State private var promoteNoticeDetail: String?
    @State private var promoteFailed = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDisconnected = isExpired || connection.state.activeProfile == nil || connection.state.health?.ok == false
        let requestScope = HostDraftScope(connection.state)
        let profileKey = "\(connection.state.activeProfile?.id ?? "")|\(connection.state.pairedGeneration)"
        let taskKey = "\(profileKey)|\(isDisconnected)"
        NaraSheet(
            title: "생각 정리",
            onClose: { dismiss() },
            footerTitle: "저장",
            isFooterDisabled: isExpired || draft == note,
            onFooterAction: {
                guard !isExpired else { return }
                save(draft)
                dismiss()
            }
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if isExpired {
                    NaraNote(message: NaraCopy.connectionExpired, tone: .failed)
                        .accessibilityIdentifier("project-scratchpad-expired-note")
                }
                NaraNote(
                    message: "임시 메모 안내",
                    reason: "화면을 이동해도 메모가 유지됩니다. 연결이 끊기거나 바뀌거나 앱을 종료하면 지워집니다.",
                    tone: .neutral
                )
                TextEditor(text: $draft)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg)
                    .frame(minHeight: AgentFlowComponentSize.composerPanel * 0.5)
                    .padding(AgentFlowSpace.u2)
                    .accessibilityLabel("다음에 살펴볼 내용")
                    .agentFlowCard()
                SectionHeading(text: "서버로 승격")
                switch loadState {
                case .loading:
                    if isDisconnected {
                        NaraNote(
                            message: SessionPromoteGate.blockReasonKo(
                                scope: connection.state.activeProfile?.scope,
                                capabilities: nil,
                                isDisconnected: true,
                                session: nil
                            ) ?? "서버 연결이 끊겨 메모를 저장할 수 없어요.",
                            tone: .offline
                        )
                        .accessibilityIdentifier("project-promote-blocked-note")
                    } else {
                        ProgressView("승격 가능한 일상 대화 확인 중")
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .accessibilityIdentifier("project-promote-loading")
                    }
                case .failed(let reason):
                    NaraNote(message: "승격 정보를 불러오지 못했어요", reason: reason, tone: .failed)
                        .accessibilityIdentifier("project-promote-load-failed")
                case let .ready(capabilities, sessions):
                    let selectedSession = sessions.first { $0.id == selectedSessionId } ?? sessions.first
                    let blockReason = SessionPromoteGate.blockReasonKo(
                        scope: connection.state.activeProfile?.scope,
                        capabilities: capabilities,
                        isDisconnected: isDisconnected,
                        session: selectedSession
                    )
                    if let blockReason {
                        NaraNote(message: blockReason, tone: .neutral)
                            .accessibilityIdentifier("project-promote-blocked-note")
                    } else if let selectedSession {
                        if sessions.count > 1 {
                            NaraFormRow(label: "대화") {
                                Picker("대화", selection: Binding(get: { selectedSession.id }, set: { selectedSessionId = $0 })) {
                                    ForEach(sessions) { Text($0.title).tag($0.id) }
                                }
                                .pickerStyle(.menu)
                                .disabled(activePromoteTarget != nil)
                                .accessibilityIdentifier("project-promote-session-picker")
                            }
                        }
                        HStack(spacing: AgentFlowSpace.u2) {
                            Button(activePromoteTarget == .note ? "저장 중…" : "노트로 저장") {
                                promote(
                                    session: selectedSession,
                                    target: .note,
                                    capabilities: capabilities,
                                    scope: requestScope,
                                    isDisconnected: isDisconnected
                                )
                            }
                            .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                            .disabled(activePromoteTarget != nil)
                            .accessibilityIdentifier("project-promote-note-button")

                            Button(activePromoteTarget == .prd ? "저장 중…" : "PRD로 저장") {
                                promote(
                                    session: selectedSession,
                                    target: .prd,
                                    capabilities: capabilities,
                                    scope: requestScope,
                                    isDisconnected: isDisconnected
                                )
                            }
                            .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                            .disabled(activePromoteTarget != nil)
                            .accessibilityIdentifier("project-promote-prd-button")
                        }
                    }
                }
                if let promoteNoticeTitle {
                    NaraNote(
                        message: promoteNoticeTitle,
                        reason: promoteNoticeDetail,
                        tone: promoteFailed ? .failed : .neutral,
                        actionTitle: "닫기",
                        onAction: {
                            self.promoteNoticeTitle = nil
                            self.promoteNoticeDetail = nil
                        }
                    )
                    .accessibilityIdentifier("project-promote-notice")
                }
            }
        }
        .interactiveDismissDisabled(note != draft)
        .task(id: taskKey) {
            if lastPromoteProfileKey != profileKey {
                lastPromoteProfileKey = profileKey
                promoteGeneration &+= 1
                activePromoteTarget = nil
                selectedSessionId = nil
            }
            loadState = .loading
            guard !isDisconnected, let client = connection.state.workspace else { return }
            let capturedScope = HostDraftScope(connection.state)
            let capturedSelected = selectedSessionId
            do {
                let context = try await client.sessionPromoteContext()
                guard !Task.isCancelled, capturedScope == HostDraftScope(connection.state) else { return }
                loadState = .ready(capabilities: context.capabilities, sessions: context.everydaySessions)
                if let capturedSelected,
                   context.everydaySessions.contains(where: { $0.id == capturedSelected }) {
                    selectedSessionId = capturedSelected
                } else {
                    selectedSessionId = context.everydaySessions.first?.id
                }
            } catch {
                guard !Task.isCancelled, capturedScope == HostDraftScope(connection.state) else { return }
                if case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
                loadState = .failed(SessionPromoteGate.errorMessageKo(for: error))
            }
        }
    }

    private func promote(
        session: ProjectSessionSummary,
        target: SessionPromoteTarget,
        capabilities: PhaseBServerCapabilities,
        scope: HostDraftScope,
        isDisconnected: Bool
    ) {
        if let reason = SessionPromoteGate.blockReasonKo(
            scope: connection.state.activeProfile?.scope,
            capabilities: capabilities,
            isDisconnected: isDisconnected,
            session: session
        ) {
            promoteFailed = true
            promoteNoticeTitle = "저장하지 못했어요"
            promoteNoticeDetail = reason
            return
        }
        promoteGeneration &+= 1
        let capturedGeneration = promoteGeneration
        let capturedProfileId = connection.state.activeProfile?.id
        activePromoteTarget = target
        promoteNoticeTitle = nil
        promoteNoticeDetail = nil
        Task {
            defer {
                if promoteGeneration == capturedGeneration {
                    activePromoteTarget = nil
                }
            }
            do {
                guard let client = connection.state.workspace else { throw DomainError.noActiveProfile }
                let outcome = try await client.promoteSession(
                    sessionId: session.id,
                    request: SessionPromoteRequest(target: target)
                )
                guard !Task.isCancelled,
                      promoteGeneration == capturedGeneration,
                      scope == HostDraftScope(connection.state),
                      capturedProfileId == connection.state.activeProfile?.id else { return }
                let summary = SessionPromoteGate.successMessageKo(for: outcome)
                promoteFailed = false
                promoteNoticeTitle = summary.title
                promoteNoticeDetail = summary.detail
            } catch {
                guard !Task.isCancelled,
                      promoteGeneration == capturedGeneration,
                      scope == HostDraftScope(connection.state),
                      capturedProfileId == connection.state.activeProfile?.id else { return }
                promoteFailed = true
                promoteNoticeTitle = "저장하지 못했어요"
                promoteNoticeDetail = SessionPromoteGate.errorMessageKo(for: error)
                if case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
            }
        }
    }
}

struct ProjectInspectionRequest: Equatable {
    let scope: DirectoryScope
    let projectID: String
    let session: ProjectSessionSummary?
    let active: Bool
    let revision: Int
}

struct ProjectInspectionState {
    struct Failure: Equatable {
        let message: String
        let reason: String

        static let generic = Failure(
            message: "대화와 Git 상태를 읽지 못했습니다.",
            reason: "연결과 권한을 확인하세요."
        )
    }

    enum Result {
        case ready(WorkspaceClient.ProjectInspection)
        case failed
    }

    private var current: ProjectInspectionRequest?
    private var result: Result?
    private var lastFailure: Failure?

    mutating func begin(_ request: ProjectInspectionRequest) {
        current = request
        result = nil
        lastFailure = nil
    }

    mutating func finish(_ value: Result, failure: Failure? = nil, for request: ProjectInspectionRequest) {
        guard !Task.isCancelled, current == request else { return }
        result = value
        lastFailure = failure
    }

    func visible(for request: ProjectInspectionRequest) -> Result? {
        current == request && request.active && request.session != nil ? result : nil
    }

    func failure(for request: ProjectInspectionRequest) -> Failure {
        guard current == request, request.active, request.session != nil else { return .generic }
        return lastFailure ?? .generic
    }

    static func failureCopy(for error: Error) -> Failure {
        switch error {
        case DomainError.serverRefused("not_a_repo", _):
            return Failure(
                message: "Git 저장소가 아니에요.",
                reason: "이 대화의 작업 폴더는 Git 저장소가 아니에요."
            )
        case DomainError.serverRefused("session_file_evidence_unavailable", let detail):
            let trimmed = detail.trimmingCharacters(in: .whitespacesAndNewlines)
            return Failure(
                message: "변경 내용을 확인할 수 없어요.",
                reason: trimmed.isEmpty ? "이 대화의 파일 변경 기록을 찾을 수 없어요." : trimmed
            )
        default:
            return .generic
        }
    }
}

extension WorkspaceClient.ProjectInspection.Changes {
    var label: String {
        switch self {
        case .clean: "없음"
        case .modified: "있음"
        case .partial: "일부만 확인"
        case .partialWithChanges: "있음 (일부만 확인)"
        }
    }
}

struct ProjectSessionInspector: View {
    let project: ProjectSummary
    let connection: ConnectionStore
    var projectsStore: ProjectsStore? = nil
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var phase
    @State private var selected: String?
    @State private var revision = 0
    @State private var state = ProjectInspectionState()
    @State private var commitMessage = ""
    @State private var stageAll = true
    @State private var gitBusy = false
    @State private var gitNotice: InspectorNotice?
    @State private var linkedPr: GitHubPrSummary?
    @State private var projectPrs: [GitHubPrSummary] = []
    @State private var prDiffTarget: GitHubPrSummary?
    @State private var prDiff: GitHubPrDiff?
    @State private var prDiffError: String?
    @State private var prDiffLoading = false
    @State private var pendingMergePr: GitHubPrSummary?
    @State private var sessionCapabilities: PhaseBServerCapabilities?
    @State private var capabilitiesFailed = false
    @State private var checkpointsState: CheckpointsLoadState = .loading
    @State private var pendingRestoreCheckpoint: SessionCheckpoint?
    @State private var restoreGeneration = 0
    @State private var lastRestoreScopeKey: String?

    var body: some View {
        let sessions = project.sessions.filter { $0.projectId == project.id && !$0.isArchived }
        let session = sessions.first { $0.id == selected } ?? sessions.first
        let scope = connection.state.activeProfile?.scope
        let canMutateGit = connection.state.canEditWorkspace && SessionGitActionGate.canMutate(scope: scope)
        let request = ProjectInspectionRequest(
            scope: DirectoryScope(connection.state), projectID: project.id, session: session,
            active: phase == .active && connection.state.health?.ok != false, revision: revision
        )
        let isInspectorDisconnected = !request.active || request.scope.profile == nil
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(spacing: 0) {
            HStack(spacing: AgentFlowSpace.u1) {
                Button {
                    dismiss()
                } label: {
                    Image(systemName: "chevron.backward")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                        .foregroundStyle(palette.fg)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .keyboardShortcut(.cancelAction)
                .accessibilityLabel("뒤로")
                .accessibilityIdentifier("project-inspector-back")
                Text("Diff")
                    .font(AgentFlowFont.title.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityLabel("Diff · PR")
                    .accessibilityAddTraits(.isHeader)
            }
            .padding(.horizontal, AgentFlowSpace.u2)
            .frame(minHeight: AgentFlowLayout.phoneHeaderHeight)
            .background(palette.bg)

            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                SectionHeading(text: "Git · 터미널")
                if let session {
                    NaraFormRow(label: "대화") {
                        Picker("대화", selection: Binding(get: { session.id }, set: { selected = $0 })) {
                            ForEach(sessions) {
                                Text($0.title)
                                    .lineLimit(1)
                                    .truncationMode(.tail)
                                    .tag($0.id)
                            }
                        }
                        .pickerStyle(.menu)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .frame(maxWidth: .infinity, alignment: .trailing)
                        .disabled(gitBusy)
                        .accessibilityIdentifier("project-inspection-session")
                    }
                    if !request.active || request.scope.profile == nil {
                        NaraNote(message: "연결 상태를 확인하세요.", tone: .offline)
                    } else {
                        switch state.visible(for: request) {
                        case .ready(let snapshot):
                            KeyValueCard(rows: [
                                ("브랜치", snapshot.branch ?? "정보 없음"),
                                ("앞섬", String(snapshot.ahead)),
                                ("뒤처짐", String(snapshot.behind)),
                                ("변경", snapshot.changes.label),
                                ("기록된 명령", "\(snapshot.commandCount)개")
                            ])
                            if canMutateGit {
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                                    TextField("커밋 메시지", text: $commitMessage)
                                        .textFieldStyle(.roundedBorder)
                                        .accessibilityIdentifier("project-git-commit-message")
                                    Toggle("모든 변경 파일 포함", isOn: $stageAll)
                                        .accessibilityIdentifier("project-git-stage-all")
                                    HStack(spacing: AgentFlowSpace.u2) {
                                        Button(gitBusy ? "처리 중…" : "커밋") {
                                            commitGit(sessionId: session.id, scope: scope)
                                        }
                                        .buttonStyle(AchromaticPrimaryButtonStyle())
                                        .disabled(gitBusy || commitMessage.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                                        .accessibilityIdentifier("project-git-commit-button")

                                        Button("푸시") {
                                            pushGit(sessionId: session.id, branch: snapshot.branch, scope: scope)
                                        }
                                        .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                                        .disabled(gitBusy)
                                        .accessibilityIdentifier("project-git-push-button")
                                    }
                                }
                                .padding(AgentFlowSpace.u3)
                                .agentFlowCard()
                            } else {
                                NaraNote(
                                    message: "보기 전용 연결에서는 커밋·푸시·PR 작업을 할 수 없습니다.",
                                    tone: .neutral
                                )
                                .accessibilityIdentifier("project-git-readonly-note")
                            }
                            if let gitNotice {
                                NaraNote(
                                    message: gitNotice.title,
                                    reason: gitNotice.message,
                                    tone: gitNotice.isFailure ? .failed : .neutral,
                                    actionTitle: "닫기",
                                    onAction: {
                                        self.gitNotice = nil
                                    }
                                )
                                .accessibilityIdentifier("project-git-notice")
                            }
                            prSection(canMutateGit: canMutateGit, scope: scope)
                            checkpointRestoreSection(
                                session: session,
                                scope: scope,
                                isDisconnected: isInspectorDisconnected
                            )
                            NaraNote(
                                message: "PR 생성 안내",
                                reason: "이 서버 버전에는 세션 전용 PR 생성 API가 없습니다. 푸시 후 데스크톱 또는 GitHub에서 PR을 열어 주세요.",
                                tone: .neutral
                            )
                            .accessibilityIdentifier("project-git-pr-note")
                        case .failed:
                            let failure = state.failure(for: request)
                            NaraNote(
                                message: failure.message,
                                reason: failure.reason,
                                tone: .failed
                            )
                        case nil:
                            ProgressView("대화와 Git 상태 읽는 중")
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        Button("새로고침") { revision += 1 }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .disabled(state.visible(for: request) == nil || gitBusy)
                    }
                } else {
                    NaraNote(message: "이 프로젝트에 확인할 대화가 없습니다.", tone: .neutral)
                }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u2)
                .padding(.bottom, AgentFlowSpace.u6)
            }
        }
        .background(palette.bg.ignoresSafeArea())
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar)
        #endif
        .task(id: request) {
            guard !Task.isCancelled else { return }
            state.begin(request)
            linkedPr = nil
            projectPrs = []
            pendingRestoreCheckpoint = nil
            sessionCapabilities = nil
            capabilitiesFailed = false
            checkpointsState = .loading
            let restoreScopeKey = "\(request.scope.profile ?? "")|\(request.scope.generation)|\(session?.id ?? "")"
            if lastRestoreScopeKey != restoreScopeKey {
                lastRestoreScopeKey = restoreScopeKey
                restoreGeneration &+= 1
            }
            guard request.active, let session, let client = connection.state.workspace,
                  request.scope == DirectoryScope(connection.state) else { return }
            do {
                let value = try await client.projectInspection(projectID: request.projectID, session: session)
                guard !Task.isCancelled, request.scope == DirectoryScope(connection.state) else { return }
                state.finish(.ready(value), for: request)
                let resolvedCaps: PhaseBServerCapabilities
                if let cached = projectsStore?.state.serverCapabilities,
                   cached.schema == PhaseBCapabilityContract.schemaVersion {
                    resolvedCaps = cached
                } else {
                    do {
                        resolvedCaps = try await client.sessionCapabilities()
                    } catch {
                        guard !Task.isCancelled, request.scope == DirectoryScope(connection.state) else { return }
                        if case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
                        capabilitiesFailed = true
                        checkpointsState = .failed(SessionRestoreGate.errorMessageKo(for: error))
                        resolvedCaps = .unavailable
                    }
                }
                guard !Task.isCancelled, request.scope == DirectoryScope(connection.state) else { return }
                if !capabilitiesFailed {
                    sessionCapabilities = resolvedCaps
                    if resolvedCaps.supportsCheckpoints {
                        do {
                            let loadedCheckpoints = try await client.fetchSessionCheckpoints(sessionId: session.id)
                            guard !Task.isCancelled, request.scope == DirectoryScope(connection.state) else { return }
                            checkpointsState = .ready(loadedCheckpoints)
                        } catch {
                            guard !Task.isCancelled, request.scope == DirectoryScope(connection.state) else { return }
                            if case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
                            checkpointsState = .failed(SessionRestoreGate.errorMessageKo(for: error))
                        }
                    } else {
                        checkpointsState = .ready([])
                    }
                }
                if let links = try? await client.fetchSessionGitHubLinks(sessionId: session.id, projectId: request.projectID),
                   !Task.isCancelled,
                   request.scope == DirectoryScope(connection.state) {
                    linkedPr = links.linkedPr
                }
                if let prs = try? await client.fetchProjectGitHubPrs(projectId: request.projectID),
                   !Task.isCancelled,
                   request.scope == DirectoryScope(connection.state) {
                    projectPrs = prs
                }
            } catch {
                guard !Task.isCancelled, request.scope == DirectoryScope(connection.state) else { return }
                state.finish(.failed, failure: ProjectInspectionState.failureCopy(for: error), for: request)
                if case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
            }
        }
        #if os(iOS)
        .fullScreenCover(item: $prDiffTarget) { pr in
            prDiffFullScreen(pr, palette: palette)
        }
        #else
        .sheet(item: $prDiffTarget) { pr in
            prDiffFullScreen(pr, palette: palette)
        }
        #endif
        .alert(
            "PR 병합 확인",
            isPresented: Binding(
                get: { pendingMergePr != nil },
                set: { if !$0 { pendingMergePr = nil } }
            ),
            presenting: pendingMergePr
        ) { pr in
            Button("스쿼시 병합", role: .destructive) {
                pendingMergePr = nil
                mergePr(pr, scope: scope)
            }
            Button("취소", role: .cancel) {
                pendingMergePr = nil
            }
        } message: { pr in
            let base = pr.baseBranch ?? "기본 브랜치"
            let shortSha = pr.headSha.map { String($0.prefix(12)) } ?? "미확인"
            Text("PR #\(pr.number)을(를) \(base) 브랜치에 스쿼시 병합할까요?\n고정 커밋 SHA: \(shortSha)")
        }
        .alert(
            "파일 되돌리기 확인",
            isPresented: Binding(
                get: { pendingRestoreCheckpoint != nil },
                set: { if !$0 { pendingRestoreCheckpoint = nil } }
            ),
            presenting: pendingRestoreCheckpoint
        ) { checkpoint in
            Button("되돌리기", role: .destructive) {
                pendingRestoreCheckpoint = nil
                restoreCheckpoint(
                    checkpoint,
                    sessions: sessions,
                    activeSessionId: session?.id,
                    requestScope: request.scope,
                    scope: scope,
                    isDisconnected: !request.active || request.scope.profile == nil
                )
            }
            Button("취소", role: .cancel) {
                pendingRestoreCheckpoint = nil
            }
        } message: { checkpoint in
            Text("체크포인트 #\(checkpoint.index) (\(checkpoint.shortCommit)) 시점으로 작업 파일을 되돌릴까요?")
        }
    }

    @ViewBuilder
    private func prDiffFullScreen(_ pr: GitHubPrSummary, palette: AgentFlowPalette) -> some View {
        VStack(spacing: 0) {
            HStack(spacing: AgentFlowSpace.u1) {
                Button {
                    prDiffTarget = nil
                } label: {
                    Image(systemName: "chevron.backward")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                        .foregroundStyle(palette.fg)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .keyboardShortcut(.cancelAction)
                .accessibilityLabel("뒤로")
                .accessibilityIdentifier("project-pr-diff-back")
                Text("PR #\(pr.number) Diff")
                    .font(AgentFlowFont.title.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityAddTraits(.isHeader)
            }
            .padding(.horizontal, AgentFlowSpace.u2)
            .frame(minHeight: AgentFlowLayout.phoneHeaderHeight)
            .background(palette.bg)

            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    if prDiffLoading {
                        ProgressView("PR 변경 내용 불러오는 중")
                    } else if let prDiffError {
                        NaraNote(message: "Diff를 불러오지 못했습니다", reason: prDiffError, tone: .failed)
                    } else if let prDiff {
                        Text("변경 파일 \(prDiff.changedFiles)개")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                        if let sha = prDiff.headSha, !sha.isEmpty {
                            Text("HEAD: \(String(sha.prefix(12)))")
                                .font(AgentFlowFont.xxs.monospaced())
                        }
                        ForEach(prDiff.files) { file in
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                Text(file.path)
                                    .font(AgentFlowFont.ui.monospaced())
                                    .lineLimit(2)
                                    .truncationMode(.middle)
                                Text("+\(file.additions) / -\(file.deletions)")
                                    .font(AgentFlowFont.xxs)
                                if let patch = file.patch, !patch.isEmpty {
                                    ScrollView(.horizontal, showsIndicators: false) {
                                        Text(verbatim: patch)
                                            .font(AgentFlowFont.xxs.monospaced())
                                            .textSelection(.enabled)
                                    }
                                    .padding(AgentFlowSpace.u2)
                                    .agentFlowCard()
                                }
                            }
                            .padding(AgentFlowSpace.u2)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .agentFlowCard()
                        }
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u2)
                .padding(.bottom, AgentFlowSpace.u6)
            }
        }
        .background(palette.bg.ignoresSafeArea())
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar)
        #endif
        .task(id: pr.id) {
            await loadPrDiff(pr)
        }
    }

    @ViewBuilder
    private func checkpointRestoreSection(
        session: ProjectSessionSummary,
        scope: MobileScope?,
        isDisconnected: Bool
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            SectionHeading(text: "체크포인트 되돌리기")
            if capabilitiesFailed {
                if case .failed(let reason) = checkpointsState {
                    NaraNote(message: "체크포인트 지원 여부를 확인하지 못했어요", reason: reason, tone: .failed)
                        .accessibilityIdentifier("project-restore-failed-note")
                } else {
                    NaraNote(message: "체크포인트 지원 여부를 확인하지 못했어요", tone: .failed)
                        .accessibilityIdentifier("project-restore-failed-note")
                }
            } else if sessionCapabilities == nil {
                ProgressView("체크포인트 확인 중")
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityIdentifier("project-restore-loading")
            } else if let blockReason = SessionRestoreGate.blockReasonKo(
                scope: scope,
                capabilities: sessionCapabilities,
                isDisconnected: isDisconnected,
                session: session
            ) {
                NaraNote(message: blockReason, tone: .neutral)
                    .accessibilityIdentifier("project-restore-blocked-note")
            } else {
                switch checkpointsState {
                case .loading:
                    ProgressView("체크포인트 목록 불러오는 중")
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityIdentifier("project-restore-loading")
                case .failed(let reason):
                    NaraNote(message: "체크포인트 목록을 불러오지 못했어요", reason: reason, tone: .failed)
                        .accessibilityIdentifier("project-restore-failed-note")
                case .ready(let checkpoints):
                    if checkpoints.isEmpty {
                        NaraNote(message: "되돌릴 체크포인트가 아직 없어요.", tone: .neutral)
                            .accessibilityIdentifier("project-restore-empty-note")
                    } else {
                        ForEach(checkpoints.sorted(by: { $0.index > $1.index })) { checkpoint in
                            HStack(spacing: AgentFlowSpace.u2) {
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                    Text("체크포인트 #\(checkpoint.index)")
                                        .font(AgentFlowFont.ui.weight(.semibold))
                                    Text(checkpoint.shortCommit)
                                        .font(AgentFlowFont.xxs.monospaced())
                                }
                                Spacer(minLength: 0)
                                Button("되돌리기") {
                                    pendingRestoreCheckpoint = checkpoint
                                }
                                .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                                .disabled(gitBusy)
                                .accessibilityIdentifier("project-restore-checkpoint-\(checkpoint.index)")
                            }
                            .padding(AgentFlowSpace.u3)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .agentFlowCard()
                        }
                    }
                }
            }
        }
    }

    private func restoreCheckpoint(
        _ checkpoint: SessionCheckpoint,
        sessions: [ProjectSessionSummary],
        activeSessionId: String?,
        requestScope: DirectoryScope,
        scope: MobileScope?,
        isDisconnected: Bool
    ) {
        guard checkpoint.sessionId == activeSessionId,
              let targetSession = sessions.first(where: { $0.id == checkpoint.sessionId }) else {
            gitNotice = InspectorNotice(
                title: "복구 오류",
                message: "선택한 대화가 바뀌어 되돌리기를 취소했어요. 다시 확인해 주세요.",
                isFailure: true
            )
            return
        }
        if let refusal = SessionRestoreGate.blockReasonKo(
            scope: scope,
            capabilities: sessionCapabilities,
            isDisconnected: isDisconnected,
            session: targetSession
        ) {
            gitNotice = InspectorNotice(title: "복구 오류", message: refusal, isFailure: true)
            return
        }
        restoreGeneration &+= 1
        let capturedGeneration = restoreGeneration
        let capturedSessionId = checkpoint.sessionId
        let capturedProfileId = connection.state.activeProfile?.id
        gitBusy = true
        gitNotice = nil
        Task {
            defer {
                gitBusy = false
            }
            do {
                guard let client = connection.state.workspace else { throw DomainError.noActiveProfile }
                let outcome = try await client.restoreSessionFiles(
                    sessionId: capturedSessionId,
                    request: SessionRestoreRequest(index: checkpoint.index)
                )
                guard !Task.isCancelled,
                      restoreGeneration == capturedGeneration,
                      capturedProfileId == connection.state.activeProfile?.id,
                      requestScope == DirectoryScope(connection.state),
                      (selected ?? sessions.first?.id) == capturedSessionId else { return }
                gitNotice = InspectorNotice(
                    title: "복구 완료",
                    message: SessionRestoreGate.successMessageKo(for: outcome),
                    isFailure: false
                )
                revision += 1
            } catch {
                guard !Task.isCancelled,
                      restoreGeneration == capturedGeneration,
                      capturedProfileId == connection.state.activeProfile?.id,
                      requestScope == DirectoryScope(connection.state) else { return }
                gitNotice = InspectorNotice(
                    title: "복구 오류",
                    message: SessionRestoreGate.errorMessageKo(for: error),
                    isFailure: true
                )
                if case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
            }
        }
    }

    @ViewBuilder
    private func prSection(canMutateGit: Bool, scope: MobileScope?) -> some View {
        let visiblePrs: [GitHubPrSummary] = {
            var rows: [GitHubPrSummary] = []
            if let linkedPr { rows.append(linkedPr) }
            for pr in projectPrs where !rows.contains(where: { $0.number == pr.number && $0.projectId == pr.projectId }) {
                rows.append(pr)
            }
            return rows
        }()
        if !visiblePrs.isEmpty {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                SectionHeading(text: "연결된 PR · 프로젝트 PR")
                ForEach(visiblePrs) { pr in
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                        Text("#\(pr.number) \(pr.title)")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .lineLimit(2)
                        Text("\(pr.state.uppercased()) · \(pr.headBranch ?? "?") → \(pr.baseBranch ?? "?")")
                            .font(AgentFlowFont.xxs)
                        HStack(spacing: AgentFlowSpace.u2) {
                            Button("Diff 보기") {
                                prDiff = nil
                                prDiffError = nil
                                prDiffTarget = pr
                            }
                            .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                            .accessibilityIdentifier("project-pr-diff-\(pr.number)")

                            if canMutateGit && pr.isOpen {
                                Button("병합") {
                                    if let refusal = SessionGitActionGate.mergeRefusalKo(scope: scope, pr: pr) {
                                        gitNotice = InspectorNotice(title: "Git 오류", message: refusal, isFailure: true)
                                    } else {
                                        pendingMergePr = pr
                                    }
                                }
                                .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                                .disabled(gitBusy || pr.headSha?.isEmpty != false)
                                .accessibilityIdentifier("project-pr-merge-\(pr.number)")
                            }
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                }
            }
        }
    }

    private func loadPrDiff(_ pr: GitHubPrSummary) async {
        prDiffLoading = true
        prDiffError = nil
        do {
            guard let client = connection.state.workspace else { throw DomainError.noActiveProfile }
            prDiff = try await client.fetchPrDiff(prNumber: pr.number, projectId: pr.projectId)
        } catch {
            prDiffError = SessionGitActionGate.errorMessageKo(for: error)
        }
        prDiffLoading = false
    }

    private func mergePr(_ pr: GitHubPrSummary, scope: MobileScope?) {
        if let refusal = SessionGitActionGate.mergeRefusalKo(scope: scope, pr: pr) {
            gitNotice = InspectorNotice(title: "Git 오류", message: refusal, isFailure: true)
            return
        }
        guard let sha = pr.headSha?.trimmingCharacters(in: .whitespacesAndNewlines), !sha.isEmpty else {
            return
        }
        gitBusy = true
        gitNotice = nil
        Task {
            defer { gitBusy = false }
            do {
                guard let client = connection.state.workspace else { throw DomainError.noActiveProfile }
                let outcome = try await client.mergePr(
                    prNumber: pr.number,
                    projectId: pr.projectId,
                    method: "squash",
                    sha: sha
                )
                let message = if let mergeSha = outcome.sha, !mergeSha.isEmpty {
                    "PR #\(pr.number) 병합 완료 (\(String(mergeSha.prefix(7))))"
                } else {
                    "PR #\(pr.number) 병합 완료"
                }
                gitNotice = InspectorNotice(title: "Git 완료", message: message, isFailure: false)
                revision += 1
            } catch {
                gitNotice = InspectorNotice(
                    title: "Git 오류",
                    message: SessionGitActionGate.errorMessageKo(for: error),
                    isFailure: true
                )
                if case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
            }
        }
    }

    private func commitGit(sessionId: String, scope: MobileScope?) {
        let trimmed = commitMessage.trimmingCharacters(in: .whitespacesAndNewlines)
        if let refusal = SessionGitActionGate.commitRefusalKo(scope: scope, message: trimmed) {
            gitNotice = InspectorNotice(title: "Git 오류", message: refusal, isFailure: true)
            return
        }
        gitBusy = true
        gitNotice = nil
        Task {
            defer { gitBusy = false }
            do {
                guard let client = connection.state.workspace else { throw DomainError.noActiveProfile }
                let outcome = try await client.commitSessionGit(
                    sessionId: sessionId,
                    request: SessionGitCommitRequest(message: trimmed, stageAll: stageAll)
                )
                commitMessage = ""
                let shortSha = String(outcome.sha.prefix(7))
                gitNotice = InspectorNotice(
                    title: "Git 완료",
                    message: shortSha.isEmpty ? "커밋을 완료했습니다." : "커밋 완료 (\(shortSha))",
                    isFailure: false
                )
                revision += 1
            } catch {
                gitNotice = InspectorNotice(
                    title: "Git 오류",
                    message: SessionGitActionGate.errorMessageKo(for: error),
                    isFailure: true
                )
                if case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
            }
        }
    }

    private func pushGit(sessionId: String, branch: String?, scope: MobileScope?) {
        if let refusal = SessionGitActionGate.pushRefusalKo(scope: scope, branch: branch) {
            gitNotice = InspectorNotice(title: "Git 오류", message: refusal, isFailure: true)
            return
        }
        gitBusy = true
        gitNotice = nil
        Task {
            defer { gitBusy = false }
            do {
                guard let client = connection.state.workspace else { throw DomainError.noActiveProfile }
                let outcome = try await client.pushSessionGit(
                    sessionId: sessionId,
                    request: SessionGitPushRequest(remote: "origin", branch: branch)
                )
                let message = if let pushedBranch = outcome.branch, !pushedBranch.isEmpty {
                    "\(outcome.remote)/\(pushedBranch) 푸시 완료"
                } else {
                    "\(outcome.remote) 푸시 완료"
                }
                gitNotice = InspectorNotice(title: "Git 완료", message: message, isFailure: false)
                revision += 1
            } catch {
                gitNotice = InspectorNotice(
                    title: "Git 오류",
                    message: SessionGitActionGate.errorMessageKo(for: error),
                    isFailure: true
                )
                if case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
            }
        }
    }
}

private struct ProjectSkillApprovalSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let project: ProjectSummary
    let connection: ConnectionStore
    let onClose: () -> Void
    @State private var snapshot: ProjectSkillTrustSnapshot?
    @State private var selectedKeys: Set<String> = []
    @State private var isLoading = true
    @State private var isSaving = false
    @State private var loadError: String?
    @State private var statusMessage: String?
    @State private var statusTone: NaraNoteTone = .neutral
    @State private var reloadNonce = 0

    private var canMutate: Bool {
        connection.state.canEditWorkspace
            && !connection.state.requiresRepair
            && connection.state.activeProfile != nil
            && connection.state.health?.ok != false
    }

    private var savedKeys: Set<String> {
        Set((snapshot?.saved ?? []).map(\.identityKey))
    }

    private var isDirty: Bool {
        snapshot?.version != nil && selectedKeys != savedKeys
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraSheet(
            title: "프로젝트 스킬 승인",
            onClose: onClose,
            footerTitle: canMutate ? (isSaving ? "저장 중…" : "승인 저장") : nil,
            isFooterDisabled: !canMutate || isSaving || isLoading || !isDirty,
            onFooterAction: {
                saveApprovals()
            }
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                NaraNote(
                    message: "프로젝트 저장소 스킬은 승인한 항목만 자동 실행·슬래시 선택에 노출돼요",
                    reason: "출처와 변경 여부를 확인한 뒤 필요한 스킬만 켜 주세요.",
                    tone: .neutral
                )
                if !canMutate {
                    NaraNote(
                        message: "보기 전용 연결에서는 스킬 승인 상태를 바꿀 수 없어요",
                        tone: .neutral
                    )
                    .accessibilityIdentifier("project-skills-readonly-note")
                }
                if let statusMessage {
                    NaraNote(message: statusMessage, tone: statusTone)
                        .accessibilityIdentifier("project-skills-status-note")
                }
                if isLoading {
                    ProgressView("프로젝트 스킬 목록을 확인하는 중")
                        .frame(maxWidth: .infinity, alignment: .leading)
                } else if let loadError {
                    NaraNote(
                        message: "프로젝트 스킬을 불러오지 못했어요",
                        reason: loadError,
                        tone: .failed,
                        actionTitle: "다시 시도",
                        onAction: { reloadNonce &+= 1 }
                    )
                } else if let snapshot {
                    ForEach(snapshot.issues) { issue in
                        NaraNote(
                            message: "프로젝트 스킬 검토가 필요해요",
                            reason: issue.messageKo,
                            tone: .warning
                        )
                        .accessibilityIdentifier("project-skills-issue-\(issue.code)")
                    }
                    if snapshot.candidates.isEmpty {
                        EmptyStateCard(
                            title: "승인이 필요한 프로젝트 스킬이 없어요",
                            detail: "이 프로젝트 폴더에서 발견된 커스텀 스킬이 없습니다."
                        )
                    } else {
                        VStack(spacing: 0) {
                            ForEach(Array(snapshot.candidates.enumerated()), id: \.element.id) { index, item in
                                if index > 0 {
                                    Rectangle()
                                        .fill(palette.line)
                                        .frame(height: AgentFlowBorder.hairline)
                                }
                                let key = item.approval.identityKey
                                let isOn = Binding<Bool>(
                                    get: { selectedKeys.contains(key) },
                                    set: { enabled in
                                        if enabled {
                                            selectedKeys.insert(key)
                                        } else {
                                            selectedKeys.remove(key)
                                        }
                                    }
                                )
                                HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                        Text(verbatim: item.name ?? item.approval.slug)
                                            .font(AgentFlowFont.ui.weight(.medium))
                                            .foregroundStyle(palette.fg)
                                        Text(verbatim: "\(item.approval.sourceLabelKo) · /\(item.approval.slug)")
                                            .font(AgentFlowFont.xxxs)
                                            .foregroundStyle(palette.fg3)
                                        if let description = item.description, !description.isEmpty {
                                            Text(verbatim: description)
                                                .font(AgentFlowFont.xxs)
                                                .foregroundStyle(palette.fg2)
                                                .fixedSize(horizontal: false, vertical: true)
                                        }
                                    }
                                    Spacer(minLength: 0)
                                    Toggle(item.approval.slug, isOn: isOn)
                                        .labelsHidden()
                                        .disabled(!canMutate || isSaving)
                                        .accessibilityIdentifier("project-skill-toggle-\(item.approval.slug)")
                                }
                                .padding(.vertical, AgentFlowSpace.u2_5)
                            }
                        }
                    }
                } else {
                    EmptyStateCard(
                        title: "프로젝트 스킬 승인은 데스크톱 소유자 전용 설정이에요",
                        detail: "이 호스트에서 프로젝트 스킬 승인 정보(projectTrust)를 제공하지 않아 모바일에서 변경할 수 없어요."
                    )
                }
            }
            .padding(.top, AgentFlowSpace.u2)
        }
        .accessibilityIdentifier("project-skill-approval-sheet")
        .task(id: "\(project.id)|\(connection.state.activeProfile?.id ?? "")|\(connection.state.pairedGeneration)|\(reloadNonce)") {
            await loadSkills()
        }
    }

    private func loadSkills() async {
        isLoading = true
        loadError = nil
        do {
            guard let client = connection.state.workspace else { throw DomainError.noActiveProfile }
            let fetched = try await client.projectSkillTrust(projectId: project.id)
            guard !Task.isCancelled else { return }
            snapshot = fetched
            selectedKeys = Set((fetched?.saved ?? []).map(\.identityKey))
            isLoading = false
        } catch {
            guard !Task.isCancelled else { return }
            if case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
            loadError = UserFacingCopy.errorMessageKo(error)
            isLoading = false
        }
    }

    private func saveApprovals() {
        guard canMutate, let snapshot, !isSaving else { return }
        guard let expectedVersion = snapshot.version else {
            statusTone = .failed
            statusMessage = "승인 버전을 확인하지 못해 저장할 수 없어요. 새로고침해 주세요."
            return
        }
        isSaving = true
        statusMessage = nil
        let approvalsToSave = snapshot.candidates
            .filter { selectedKeys.contains($0.approval.identityKey) }
            .map(\.approval)
        Task {
            defer { isSaving = false }
            do {
                guard let client = connection.state.workspace else { throw DomainError.noActiveProfile }
                try await client.saveProjectSkillApprovals(
                    projectId: project.id,
                    approvals: approvalsToSave,
                    expectedVersion: expectedVersion
                )
                guard !Task.isCancelled else { return }
                statusTone = .neutral
                statusMessage = "프로젝트 스킬 승인을 저장했어요."
                reloadNonce &+= 1
            } catch {
                guard !Task.isCancelled else { return }
                if case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
                statusTone = .failed
                if case DomainError.serverRefused(let code, _) = error,
                   code == "http_409" || code.contains("conflict") || code.contains("version") {
                    statusMessage = "다른 곳에서 승인 목록이 바뀌었어요. 최신 상태를 다시 불러왔어요."
                    reloadNonce &+= 1
                } else {
                    statusMessage = UserFacingCopy.errorMessageKo(error)
                }
            }
        }
    }
}
