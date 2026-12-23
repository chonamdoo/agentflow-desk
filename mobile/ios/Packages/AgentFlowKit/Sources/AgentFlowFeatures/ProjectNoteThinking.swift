import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

extension ProjectNotes {
    func restore(_ project: String, in source: DirectoryScope, from workspace: WorkspaceClient?) async {
        guard let workspace, value(for: project, in: source).isEmpty else { return }
        let opened = editor(for: project, in: source)
        guard let text = try? await workspace.projectNote(project, in: vault),
              value(for: project, in: source).isEmpty else { return }
        save(text, from: opened)
    }

    func keep(_ text: String, from editor: Editor, to workspace: WorkspaceClient?) async throws {
        save(text, from: editor)
        try await workspace?.saveProjectNote(text, for: editor.project, in: vault)
    }

    func clear(ifStill sent: String, from editor: Editor, to workspace: WorkspaceClient) async {
        if value(for: editor.project, in: editor.scope) == sent {
            save("", from: editor)
        }
        if (try? await workspace.projectNote(editor.project, in: vault)) == sent {
            try? await workspace.saveProjectNote("", for: editor.project, in: vault)
        }
    }
}

@MainActor @Observable
final class ProjectNoteThinking {
    private struct Slot: Hashable {
        let profile: String?
        let project: String

        init(_ editor: ProjectNotes.Editor) {
            profile = editor.scope.profile
            project = editor.project
        }
    }

    @ObservationIgnored var workspace: @MainActor (ConnectionStore) -> WorkspaceClient? = { $0.state.workspace }
    private var sending: Set<Slot> = []
    private var failures: [Slot: String] = [:]
    private static let unsaved = "메모를 이 기기에 저장하지 못했어요."

    func isSending(_ editor: ProjectNotes.Editor) -> Bool {
        sending.contains(Slot(editor))
    }

    func failure(_ editor: ProjectNotes.Editor) -> String? {
        failures[Slot(editor)]
    }

    func keep(_ text: String, from editor: ProjectNotes.Editor, notes: ProjectNotes, connection: ConnectionStore) {
        guard editor.scope == DirectoryScope(connection.state) else { return }
        let slot = Slot(editor)
        let client = workspace(connection)
        notes.save(text, from: editor)
        failures[slot] = nil
        Task {
            do {
                try await notes.keep(text, from: editor, to: client)
            } catch {
                failures[slot] = Self.unsaved
            }
        }
    }

    func start(
        _ text: String,
        from editor: ProjectNotes.Editor,
        notes: ProjectNotes,
        connection: ConnectionStore,
        opened: @escaping @MainActor (String) -> Void
    ) {
        let slot = Slot(editor)
        let prompt = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !prompt.isEmpty,
              editor.scope == DirectoryScope(connection.state),
              let client = workspace(connection),
              sending.insert(slot).inserted else { return }
        failures[slot] = nil
        Task {
            defer { sending.remove(slot) }
            do {
                try await notes.keep(text, from: editor, to: client)
            } catch {
                failures[slot] = Self.unsaved
                return
            }
            do {
                let sessionId = try await client.startThinking(prompt)
                await notes.clear(ifStill: text, from: editor, to: client)
                opened(sessionId)
            } catch {
                failures[slot] = Self.message(for: error)
                if case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
            }
        }
    }

    private static func message(for error: Error) -> String {
        let unanswered = "응답을 받지 못했어요. 대화가 시작됐을 수 있으니 지난 생각 정리를 확인해 주세요."
        guard let failure = error as? DomainError else { return unanswered }
        switch failure {
        case .serverRefused, .invalidInput, .unauthorized, .keychainLocked:
            break
        case .transportFailure(let kind, _) where kind.requestNeverLeftDevice:
            break
        default:
            return unanswered
        }
        return "생각 세션을 시작할 수 없습니다. \(failure.userFacingMessageKo)"
    }
}

struct ProjectNoteThinkButton: View {
    let text: String
    let editor: ProjectNotes.Editor
    let notes: ProjectNotes
    let connection: ConnectionStore
    let opened: @MainActor (String) -> Void

    private var blocked: String? {
        if connection.state.activeProfile?.scope == .readonly {
            return "보기 전용 기기에서는 생각 정리를 시작할 수 없어요."
        }
        return connection.state.canEditWorkspace ? nil : "연결 상태를 확인하세요."
    }

    var body: some View {
        let sending = notes.thinking.isSending(editor)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Button(sending ? "시작하는 중" : "생각 정리 시작") {
                notes.thinking.start(text, from: editor, notes: notes, connection: connection, opened: opened)
            }
            .buttonStyle(AchromaticPrimaryButtonStyle())
            .disabled(sending || blocked != nil || text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            .accessibilityIdentifier("project-note-think")
            Text("프로젝트와 분리된 임시 작업 공간")
                .font(.footnote)
            if let blocked {
                Text(blocked)
                    .font(.footnote)
                    .accessibilityIdentifier("project-note-think-reason")
            }
            if let failure = notes.thinking.failure(editor) {
                Text(failure)
                    .font(.footnote)
                    .accessibilityIdentifier("project-note-think-failure")
            }
        }
    }
}

struct ProjectNoteEraseButton: View {
    let hasMemo: Bool
    let sending: Bool
    let erase: () -> Void
    @State private var asking = false

    var body: some View {
        Button("지우기", role: .destructive) { asking = true }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .disabled(!hasMemo || sending)
            .accessibilityIdentifier("project-note-erase")
            .alert("메모를 지울까요?", isPresented: $asking) {
                Button("지우기", role: .destructive) {
                    if !sending { erase() }
                }
                Button("취소", role: .cancel) {}
            } message: {
                Text("이 iPhone에 남긴 메모를 지워요. 이미 보낸 대화는 그대로예요.")
            }
    }
}

struct ProjectNotePastThoughts: View {
    let sessions: [ProjectSessionSummary]
    let open: @MainActor (String) -> Void

    var body: some View {
        if !sessions.isEmpty {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                SectionHeading(text: "지난 생각 정리")
                VStack(spacing: AgentFlowSpace.u2) {
                    ForEach(sessions) { session in
                        Button { open(session.id) } label: {
                            NavRowLabel(
                                title: session.title,
                                subtitle: session.updatedAt?.formatted(date: .abbreviated, time: .shortened)
                            )
                        }
                        .accessibilityIdentifier("project-note-past-\(session.id)")
                    }
                }
                .buttonStyle(TactileCardButtonStyle())
                .agentFlowCard()
            }
        }
    }
}
