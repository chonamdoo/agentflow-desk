import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

@MainActor @Observable
final class ProjectNotes {
    struct Editor: Equatable {
        let project: String
        let scope: DirectoryScope
        let generation: UUID
    }

    let thinking = ProjectNoteThinking()
    private var generation = UUID()
    private var scope: DirectoryScope?
    private var saved: [String: String] = [:]
    private var settled: Set<String> = []
    private var unread: Set<String> = []
    @ObservationIgnored private var lastStep: Task<Void, Never>?

    func select(_ next: DirectoryScope) {
        guard next != scope else { return }
        generation = UUID()
        saved.removeAll()
        settled.removeAll()
        unread.removeAll()
        scope = next
    }

    func inOrder<Value: Sendable>(_ step: @escaping @MainActor () async throws -> Value) -> Task<Value, Error> {
        let previous = lastStep
        let task: Task<Value, Error> = Task {
            await previous?.value
            return try await step()
        }
        lastStep = Task { _ = await task.result }
        return task
    }

    func isCurrent(_ editor: Editor) -> Bool {
        editor.generation == generation && editor.scope == scope
    }

    func isSettled(_ editor: Editor) -> Bool {
        !isCurrent(editor) || settled.contains(editor.project)
    }

    func isUnread(_ editor: Editor) -> Bool {
        isCurrent(editor) && unread.contains(editor.project)
    }

    func markUnread(_ isUnread: Bool, for editor: Editor) {
        guard isCurrent(editor) else { return }
        if isUnread {
            unread.insert(editor.project)
        } else {
            unread.remove(editor.project)
        }
    }

    func forget(_ sent: String, from editor: Editor) {
        guard let scope, scope.profile == editor.scope.profile, saved[editor.project] == sent else { return }
        save("", for: editor.project, in: scope)
    }

    func editor(for project: String, in source: DirectoryScope) -> Editor {
        Editor(project: project, scope: source, generation: generation)
    }

    func save(_ text: String, from editor: Editor) {
        guard editor.generation == generation else { return }
        save(text, for: editor.project, in: editor.scope)
    }

    func value(for project: String, in source: DirectoryScope) -> String {
        guard source == scope, source.profile != nil else { return "" }
        return saved[project] ?? ""
    }

    func save(_ text: String, for project: String, in source: DirectoryScope) {
        guard source == scope, source.profile != nil else { return }
        saved[project] = text.isEmpty ? nil : text
        settled.insert(project)
    }
}

struct ProjectWorkspaceTools: View {
    let project: ProjectSummary
    let connection: ConnectionStore
    var projects: ProjectsStore? = nil
    @Environment(ProjectNotes.self) private var notes
    @Environment(AppRouter.self) private var router: AppRouter?
    @State private var panel: Panel?

    private enum Panel: Identifiable {
        case note(ProjectNotes.Editor, String)
        case inspection
        var id: String {
            switch self {
            case .note: "note"
            case .inspection: "inspection"
            }
        }
    }

    var body: some View {
        let scope = DirectoryScope(connection.state)
        let editor = notes.editor(for: project.id, in: scope)
        let note = notes.value(for: project.id, in: scope)
        VStack(spacing: AgentFlowSpace.u2) {
            Button { openNote(in: scope) } label: {
                NavRowLabel(title: "생각 정리", subtitle: note.isEmpty ? "이 프로젝트에서 잠시 사용할 메모" : "작성한 메모 이어서 보기")
            }
            .accessibilityIdentifier("project-local-note")
            if let failure = notes.failure(editor) {
                Text(failure)
                    .font(.footnote)
                    .accessibilityIdentifier("project-local-note-failure")
            }
            Divider()
            Button { panel = .inspection } label: {
                NavRowLabel(title: "Diff · PR", subtitle: "대화별 Git 상태와 터미널 명령 수")
            }
            .accessibilityIdentifier("project-session-inspection")
        }
        .buttonStyle(TactileCardButtonStyle())
        .agentFlowCard()
        .onChange(of: editor) { _, _ in panel = nil }
        .task(id: editor) { await notes.restore(project.id, in: scope, from: connection.state.workspace) }
        .sheet(item: $panel) { panel in
            switch panel {
            case let .note(opened, initial):
                if opened == editor {
                    ProjectScratchpad(
                        note: initial, draft: initial, editor: opened, notes: notes, connection: connection,
                        opened: { sessionId in
                            self.panel = nil
                            router?.push(.thinkSession(sessionId: sessionId))
                        },
                        projects: projects
                    ) { text in
                        notes.thinking.keep(text, from: opened, notes: notes, connection: connection)
                    }
                }
            case .inspection:
                ProjectSessionInspector(project: project, connection: connection)
            }
        }
    }

    private func openNote(in scope: DirectoryScope) {
        let editor = notes.editor(for: project.id, in: scope)
        Task {
            await notes.restore(project.id, in: scope, from: connection.state.workspace)
            guard editor == notes.editor(for: project.id, in: DirectoryScope(connection.state)) else { return }
            panel = .note(editor, notes.value(for: project.id, in: scope))
        }
    }
}

struct ProjectScratchpad: View {
    let note: String
    @State var draft: String
    let editor: ProjectNotes.Editor
    let notes: ProjectNotes
    let connection: ConnectionStore
    let opened: @MainActor (String) -> Void
    var projects: ProjectsStore? = nil
    let save: (String) -> Void
    @Environment(\.dismiss) var dismiss
    @State var erased = false

    private var original: String { erased ? "" : note }

    func erase() {
        draft = ""
        erased = true
        notes.thinking.erase(from: editor, notes: notes, connection: connection)
    }

    var body: some View {
        let sending = notes.thinking.isSending(editor)
        let kept = notes.value(for: editor.project, in: editor.scope)
        let unread = notes.isUnread(editor)
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    Text("이 iPhone에만 남아요. 누르기 전에는 보내지 않아요.")
                        .font(.footnote)
                        .accessibilityIdentifier("project-note-local")
                    TextEditor(text: $draft)
                        .accessibilityLabel("다음에 살펴볼 내용")
                        .frame(minHeight: 200)
                        .agentFlowCard()
                        .disabled(sending)
                    ProjectNoteThinkButton(
                        text: draft, editor: editor, notes: notes, connection: connection,
                        opened: { sessionId in
                            projects?.send(.load)
                            if !notes.thinking.isMemoClosed(editor) { opened(sessionId) }
                        }
                    )
                    ProjectNoteEraseButton(
                        hasMemo: !draft.isEmpty || !kept.isEmpty || unread, sending: sending, erase: erase
                    )
                    ProjectNotePastThoughts(sessions: projects?.state.thinkSessions ?? []) { sessionId in
                        if draft != original && !draft.isEmpty { save(draft) }
                        opened(sessionId)
                    }
                }
                .padding(AgentFlowSpace.u4)
            }
            .navigationTitle("생각 정리")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("취소") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("저장") { save(draft); dismiss() }.disabled(draft == original || unread)
                }
            }
        }
        .interactiveDismissDisabled(original != draft)
        .onAppear { notes.thinking.memoAppeared(editor) }
        .onDisappear { notes.thinking.memoDisappeared(editor) }
        .onChange(of: notes.thinking.failure(editor)) { _, failure in
            if failure != nil { projects?.send(.load) }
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
    enum Result {
        case ready(WorkspaceClient.ProjectInspection)
        case failed
    }

    private var current: ProjectInspectionRequest?
    private var result: Result?

    mutating func begin(_ request: ProjectInspectionRequest) {
        current = request
        result = nil
    }

    mutating func finish(_ value: Result, for request: ProjectInspectionRequest) {
        guard !Task.isCancelled, current == request else { return }
        result = value
    }

    func visible(for request: ProjectInspectionRequest) -> Result? {
        current == request && request.active && request.session != nil ? result : nil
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

private struct ProjectSessionInspector: View {
    let project: ProjectSummary
    let connection: ConnectionStore
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @State private var selected: String?
    @State private var revision = 0
    @State private var refresh = 0
    @State private var state = ProjectInspectionState()

    var body: some View {
        let sessions = project.sessions.filter { $0.projectId == project.id && !$0.isArchived }
        let session = sessions.first { $0.id == selected } ?? sessions.first
        let request = ProjectInspectionRequest(
            scope: DirectoryScope(connection.state), projectID: project.id, session: session,
            active: phase == .active && connection.state.health?.ok != false, revision: revision
        )
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    SectionHeading(text: "Git · 터미널")
                    if let session {
                        Picker("대화", selection: Binding(get: { session.id }, set: { selected = $0 })) {
                            ForEach(sessions) { Text($0.title).tag($0.id) }
                        }
                        .pickerStyle(.menu)
                        .accessibilityIdentifier("project-inspection-session")
                        if !request.active || request.scope.profile == nil {
                            Text("연결 상태를 확인하세요.")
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
                            case .failed:
                                Text("대화와 Git 상태를 함께 읽지 못했습니다. 연결과 권한을 확인하세요.")
                            case nil:
                                ProgressView("대화와 Git 상태 읽는 중")
                            }
                            Button("새로고침") {
                                refresh += 1
                                revision += 1
                            }
                            .disabled(state.visible(for: request) == nil)
                        }
                        SessionGitPanel(
                            session: session, connection: connection, revision: revision, refresh: refresh,
                            onChanged: { revision += 1 }
                        )
                            .id(SessionGitPanel.Identity(scope: request.scope, sessionID: session.id))
                    } else {
                        Text("이 프로젝트에 확인할 대화가 없습니다.")
                    }
                }
                .padding(AgentFlowSpace.u4)
            }
            .navigationTitle("Diff · PR")
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("닫기") { dismiss() } } }
        }
        .task(id: request) {
            guard !Task.isCancelled else { return }
            state.begin(request)
            guard request.active, let session, let client = connection.state.workspace,
                  request.scope == DirectoryScope(connection.state) else { return }
            do {
                let value = try await client.projectInspection(projectID: request.projectID, session: session)
                guard request.scope == DirectoryScope(connection.state) else { return }
                state.finish(.ready(value), for: request)
            } catch {
                guard !Task.isCancelled, request.scope == DirectoryScope(connection.state) else { return }
                state.finish(.failed, for: request)
                if case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
            }
        }
    }
}
