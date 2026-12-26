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

    private var generation = UUID()
    private var scope: DirectoryScope?
    private var saved: [String: String] = [:]

    func select(_ next: DirectoryScope) {
        guard next != scope else { return }
        generation = UUID()
        saved.removeAll()
        scope = next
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
    }
}

struct ProjectWorkspaceTools: View {
    let project: ProjectSummary
    let connection: ConnectionStore
    @Environment(ProjectNotes.self) private var notes
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    @State private var panel: Panel?
    @State private var openedPanelId: String?

    private enum Panel: Identifiable {
        case note(ProjectNotes.Editor, String)
        case inspection
        var id: String {
            switch self {
            case .note: "project-tools-note"
            case .inspection: "project-tools-inspection"
            }
        }
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let scope = DirectoryScope(connection.state)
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
            item: $panel,
            onDismiss: {
                if let old = openedPanelId {
                    NaraSheetSlotHelper.release(id: old, coordinator: sheetCoordinator)
                }
                openedPanelId = nil
            }
        ) { panel in
            switch panel {
            case let .note(opened, initial):
                if opened == editor {
                    ProjectScratchpad(note: initial, draft: initial) { text in
                        guard opened.scope == DirectoryScope(connection.state) else { return }
                        notes.save(text, from: opened)
                    }
                }
            case .inspection:
                ProjectSessionInspector(project: project, connection: connection)
            }
        }
    }
}

private struct ProjectScratchpad: View {
    let note: String
    @State var draft: String
    let save: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraSheet(
            title: "생각 정리",
            onClose: { dismiss() },
            footerTitle: "저장",
            isFooterDisabled: draft == note,
            onFooterAction: {
                save(draft)
                dismiss()
            }
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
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
            }
        }
        .interactiveDismissDisabled(note != draft)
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
    @State private var state = ProjectInspectionState()

    var body: some View {
        let sessions = project.sessions.filter { $0.projectId == project.id && !$0.isArchived }
        let session = sessions.first { $0.id == selected } ?? sessions.first
        let request = ProjectInspectionRequest(
            scope: DirectoryScope(connection.state), projectID: project.id, session: session,
            active: phase == .active && connection.state.health?.ok != false, revision: revision
        )
        NaraSheet(title: "Diff · PR", onClose: { dismiss() }) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                SectionHeading(text: "Git · 터미널")
                if let session {
                    NaraFormRow(label: "대화") {
                        Picker("대화", selection: Binding(get: { session.id }, set: { selected = $0 })) {
                            ForEach(sessions) { Text($0.title).tag($0.id) }
                        }
                        .pickerStyle(.menu)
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
                        case .failed:
                            NaraNote(
                                message: "대화와 Git 상태를 읽지 못했습니다.",
                                reason: "연결과 권한을 확인하세요.",
                                tone: .failed
                            )
                        case nil:
                            ProgressView("대화와 Git 상태 읽는 중")
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        Button("새로고침") { revision += 1 }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .disabled(state.visible(for: request) == nil)
                    }
                } else {
                    NaraNote(message: "이 프로젝트에 확인할 대화가 없습니다.", tone: .neutral)
                }
            }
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
