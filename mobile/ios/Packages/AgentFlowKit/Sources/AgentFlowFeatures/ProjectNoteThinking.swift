import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

extension ProjectNotes {
    func failure(_ editor: Editor) -> String? {
        isUnread(editor) ? "저장된 메모를 읽지 못했어요. 새로 쓰려면 먼저 지워 주세요." : thinking.failure(editor)
    }

    func restore(_ project: String, in source: DirectoryScope, from workspace: WorkspaceClient?) async {
        let opened = editor(for: project, in: source)
        guard let workspace, !isSettled(opened) else { return }
        let stored = await inOrder { try await workspace.projectNote(project) }.result
        guard !isSettled(opened) else { return }
        switch stored {
        case .success(let text):
            markUnread(false, for: opened)
            if !text.isEmpty { save(text, from: opened) }
        case .failure(let error):
            if (error as? DomainError) != .noActiveProfile { markUnread(true, for: opened) }
        }
    }

    func keep(_ text: String, from editor: Editor, to workspace: WorkspaceClient?) -> Task<Void, Error> {
        save(text, from: editor)
        return inOrder { [self] in
            guard !isUnread(editor) else { throw ProjectNoteUnreadable() }
            do {
                try await workspace?.saveProjectNote(text, for: editor.project)
            } catch let unreadable as ProjectNoteUnreadable {
                markUnread(true, for: editor)
                throw unreadable
            }
        }
    }

    func erase(from editor: Editor, in workspace: WorkspaceClient?) -> Task<Void, Error> {
        save("", from: editor)
        return inOrder { [self] in
            try await workspace?.eraseProjectNote(editor.project)
            markUnread(false, for: editor)
        }
    }

    func clear(ifStill sent: String, from editor: Editor, to workspace: WorkspaceClient) async {
        forget(sent, from: editor)
        _ = await inOrder { try await workspace.eraseProjectNote(editor.project, ifStill: sent) }.result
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

    private struct Notice: Hashable {
        let slot: Slot
        let pairing: UInt64

        init(_ editor: ProjectNotes.Editor) {
            slot = Slot(editor)
            pairing = editor.scope.generation
        }
    }

    @ObservationIgnored var workspace: @MainActor (ConnectionStore) -> WorkspaceClient? = { $0.state.workspace }
    private var sending: Set<Slot> = []
    private var failures: [Notice: String] = [:]
    private var reportSeq: [Notice: Int] = [:]
    private var closed: Set<Slot> = []
    private static let unsaved = "메모를 이 기기에 저장하지 못했어요."

    func isSending(_ editor: ProjectNotes.Editor) -> Bool {
        sending.contains(Slot(editor))
    }

    func failure(_ editor: ProjectNotes.Editor) -> String? {
        failures[Notice(editor)]
    }

    func memoAppeared(_ editor: ProjectNotes.Editor) {
        closed.remove(Slot(editor))
    }

    func memoDisappeared(_ editor: ProjectNotes.Editor) {
        closed.insert(Slot(editor))
    }

    func isMemoClosed(_ editor: ProjectNotes.Editor) -> Bool {
        closed.contains(Slot(editor))
    }

    func keep(_ text: String, from editor: ProjectNotes.Editor, notes: ProjectNotes, connection: ConnectionStore) {
        guard editor.scope == DirectoryScope(connection.state) else { return }
        guard let client = workspace(connection) else {
            notes.save(text, from: editor)
            beginNotice(Notice(editor), message: Self.unsaved)
            return
        }
        report(notes.keep(text, from: editor, to: client), for: Notice(editor))
    }

    func erase(from editor: ProjectNotes.Editor, notes: ProjectNotes, connection: ConnectionStore) {
        guard editor.scope == DirectoryScope(connection.state) else { return }
        guard let client = workspace(connection) else {
            notes.save("", from: editor)
            beginNotice(Notice(editor), message: Self.unsaved)
            return
        }
        report(notes.erase(from: editor, in: client), for: Notice(editor))
    }

    @discardableResult
    private func beginNotice(_ notice: Notice, message: String? = nil) -> Int {
        let seq = (reportSeq[notice] ?? 0) &+ 1
        reportSeq[notice] = seq
        failures[notice] = message
        return seq
    }

    private func report(_ step: Task<Void, Error>, for notice: Notice) {
        let seq = beginNotice(notice)
        Task {
            do {
                try await step.value
                if reportSeq[notice] == seq, failures[notice] == Self.unsaved { failures[notice] = nil }
            } catch {
                if reportSeq[notice] == seq { failures[notice] = Self.unsaved }
            }
        }
    }

    func start(
        _ text: String,
        from editor: ProjectNotes.Editor,
        notes: ProjectNotes,
        connection: ConnectionStore,
        opened: @escaping @MainActor (String) -> Void,
        failedAfterClosing: @escaping @MainActor () -> Void = {}
    ) {
        let slot = Slot(editor)
        let notice = Notice(editor)
        let prompt = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !prompt.isEmpty,
              editor.scope == DirectoryScope(connection.state),
              let client = workspace(connection),
              sending.insert(slot).inserted else { return }
        beginNotice(notice)
        let stored = notes.keep(text, from: editor, to: client)
        Task {
            defer { sending.remove(slot) }
            do {
                try await stored.value
            } catch {
                failures[notice] = Self.unsaved
                return
            }
            do {
                let sessionId = try await client.startThinking(prompt)
                let current = DirectoryScope(connection.state)
                if editor.scope.profile != current.profile || editor.scope.generation == current.generation {
                    await notes.clear(ifStill: text, from: editor, to: client)
                }
                guard Self.isSameComputer(editor, connection) else { return }
                opened(sessionId)
            } catch {
                failures[notice] = Self.message(for: error)
                if isMemoClosed(editor), Self.isSameComputer(editor, connection) { failedAfterClosing() }
                if case DomainError.unauthorized = error, Self.isSameComputer(editor, connection) {
                    connection.send(.sessionUnauthorized)
                }
            }
        }
    }

    private static func isSameComputer(_ editor: ProjectNotes.Editor, _ connection: ConnectionStore) -> Bool {
        let current = DirectoryScope(connection.state)
        return editor.scope.profile == current.profile && editor.scope.generation == current.generation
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
    var failedAfterClosing: @MainActor () -> Void = {}

    private var blocked: String? {
        if connection.state.activeProfile?.scope == .readonly {
            return "보기 전용 기기에서는 생각 정리를 시작할 수 없어요."
        }
        return connection.state.canEditWorkspace ? nil : "연결 상태를 확인하세요."
    }

    var body: some View {
        let sending = notes.thinking.isSending(editor)
        let blank = text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Button(sending ? "시작하는 중" : "생각 정리 시작") {
                notes.thinking.start(
                    text, from: editor, notes: notes, connection: connection,
                    opened: opened, failedAfterClosing: failedAfterClosing
                )
            }
            .buttonStyle(AchromaticPrimaryButtonStyle())
            .disabled(sending || blocked != nil || notes.isUnread(editor) || blank)
            .accessibilityIdentifier("project-note-think")
            Text("프로젝트와 분리된 임시 작업 공간")
                .font(.footnote)
            if let blocked {
                Text(blocked)
                    .font(.footnote)
                    .accessibilityIdentifier("project-note-think-reason")
            }
            if let failure = notes.failure(editor) {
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
