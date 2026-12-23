import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Observation
import SwiftUI

@MainActor
@Observable
final class SessionArchiving {
    struct Prompt: Identifiable, Equatable {
        enum Question: Equatable {
            case open([WorkTask])
            case unread
            case notStopped(count: Int, tasks: [WorkTask])
        }

        let id: String
        let question: Question
        var failure: WorkTasksFailure?

        var tasks: [WorkTask] {
            switch question {
            case .open(let tasks), .notStopped(_, let tasks): tasks
            case .unread: []
            }
        }

        var stopFailed: Bool {
            if case .notStopped = question { true } else { false }
        }

        var title: String {
            switch question {
            case .open(let tasks): "끝나지 않은 작업이 \(tasks.count)개 있어요"
            case .unread: "작업 목록을 읽지 못했어요"
            case .notStopped(let count, _): "작업 \(count)개를 멈추지 못했어요"
            }
        }

        var detail: String {
            switch question {
            case .open: "작업을 어떻게 할지 골라 주세요."
            case .unread: "끝나지 않은 작업이 있는지 알 수 없어요. 작업을 어떻게 할지 골라 주세요."
            case .notStopped(_, let tasks):
                !tasks.isEmpty && tasks.allSatisfy(\.startIsUnknown)
                    ? "시작됐는지 확인하지 못한 작업이에요. 그래서 대화를 아직 보관하지 않았어요."
                    : "멈췄는지 확인하지 못한 작업이에요. 그래서 대화를 아직 보관하지 않았어요."
            }
        }

        var keepLabel: String {
            guard case .notStopped(let count, _) = question else { return "작업은 계속하고 보관하기" }
            return count == 1 ? "이 작업은 두고 보관하기" : "이 작업들은 두고 보관하기"
        }

        func note(after choice: OpenTasksChoice) -> String {
            switch (choice, question) {
            case (.stop, .unread): "끝나지 않은 작업이 있었다면 멈췄어요. 바뀐 파일은 남아 있어요."
            case (.stop, _): "작업 \(tasks.count)개를 모두 멈췄어요. 바뀐 파일은 남아 있어요."
            case (.keep, .notStopped(let count, _)): "확인하지 못한 작업 \(count)개는 그대로 뒀어요."
            case (.keep, .unread): "끝나지 않은 작업이 있었다면 계속해요. 확인할 일이 생기면 확인 화면에 나와요."
            case (.keep, .open(let tasks)): "작업 \(tasks.count)개는 계속하고 있어요. 확인할 일이 생기면 확인 화면에 나와요."
            }
        }
    }

    private enum Step: Sendable {
        case ask(Prompt.Question, WorkTasksFailure?)
        case archived(SessionArchiveOutcome)
    }

    let action = WorkspaceAction()
    var prompt: Prompt?
    var confirming = false
    private(set) var reading: WorkspaceAction?
    @ObservationIgnored private var returnsToConfirmation = false

    var rereading: Bool { reading?.busy == true }

    func promptDismissed() {
        guard returnsToConfirmation else { return }
        returnsToConfirmation = false
        confirming = true
    }

    func archive(
        _ session: ProjectSessionSummary,
        choice: OpenTasksChoice?,
        readsWorkTasks: Bool,
        connection: ConnectionStore,
        success: @escaping @MainActor (_ outcome: SessionArchiveOutcome, _ tasksNote: String?) -> Void
    ) {
        let asked = prompt
        reading = nil
        returnsToConfirmation = false
        action.runResult(connection, operation: { client -> Step in
            if choice == nil, readsWorkTasks, let question = try await Self.question(about: session.id, client) {
                return question
            }
            switch try await client.archive(session, stoppingWorkTasks: choice == .stop) {
            case .archived(let outcome):
                return .archived(outcome)
            case .notStopped(let count):
                return try await Self.notStopped(count, sessionId: session.id, client)
            }
        }, success: { [weak self] step in
            switch step {
            case .ask(let question, let failure):
                self?.prompt = Prompt(id: session.id, question: question, failure: failure)
            case .archived(let outcome):
                self?.prompt = nil
                success(outcome, choice.flatMap { asked?.note(after: $0) })
            }
        })
    }

    func reread(_ session: ProjectSessionSummary, connection: ConnectionStore) {
        guard !action.busy, !rereading, let question = prompt?.question else { return }
        let read = WorkspaceAction()
        reading = read
        action.failure = nil
        read.runResult(connection, operation: { client in
            try await Self.unfinished(session.id, client)
        }, success: { [weak self] found in
            guard let self, self.reading === read, self.prompt != nil else { return }
            self.reading = nil
            if found.failure == nil, found.tasks.isEmpty {
                self.returnsToConfirmation = true
                self.prompt = nil
                return
            }
            let next: Prompt.Question = if case .notStopped(let count, _) = question {
                .notStopped(count: count, tasks: found.tasks.filter { $0.status != .paused })
            } else {
                found.failure == nil ? .open(found.tasks) : .unread
            }
            self.prompt = Prompt(id: session.id, question: next, failure: found.failure)
        })
    }

    private nonisolated static func question(about sessionId: String, _ client: WorkspaceClient) async throws -> Step? {
        let read = try await unfinished(sessionId, client)
        if read.failure != nil { return .ask(.unread, read.failure) }
        return read.tasks.isEmpty ? nil : .ask(.open(read.tasks), nil)
    }

    private nonisolated static func notStopped(_ count: Int, sessionId: String, _ client: WorkspaceClient) async throws -> Step {
        do {
            let read = try await unfinished(sessionId, client)
            return .ask(.notStopped(count: count, tasks: read.tasks.filter { $0.status != .paused }), read.failure)
        } catch DomainError.unauthorized {
            return .ask(.notStopped(count: count, tasks: []), WorkTasksFailure(DomainError.unauthorized))
        }
    }

    private nonisolated static func unfinished(
        _ sessionId: String, _ client: WorkspaceClient
    ) async throws -> (tasks: [WorkTask], failure: WorkTasksFailure?) {
        do {
            return (try await client.workTasks(sessionId: sessionId)?.tasks.filter(\.isUnfinished) ?? [], nil)
        } catch {
            if error is CancellationError { throw error }
            if case DomainError.unauthorized = error { throw error }
            return ([], WorkTasksFailure(error))
        }
    }
}

struct ArchiveTasksSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let prompt: SessionArchiving.Prompt
    let busy: Bool
    var rereading = false
    let failure: String?
    let choose: (OpenTasksChoice) -> Void
    let reread: () -> Void
    let close: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text(prompt.title)
                    .font(AgentFlowFont.h2)
                    .foregroundStyle(palette.fg)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("archive-tasks-title")
                Text(prompt.detail)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg2)
                if let failure = prompt.failure {
                    WorkTasksUnavailable(failure: failure, reload: reread)
                        .disabled(busy || rereading)
                }
                ForEach(prompt.tasks) { row($0, palette) }
                if let failure { RefusalNoticeBanner(title: "보관하지 못했어요", detail: failure) }
                VStack(spacing: AgentFlowSpace.u2) {
                    Button(prompt.keepLabel) { choose(.keep) }
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                        .accessibilityIdentifier("archive-tasks-keep")
                    if !prompt.stopFailed {
                        Button("모두 멈추고 보관하기") { choose(.stop) }
                            .buttonStyle(DangerButtonStyle())
                            .accessibilityIdentifier("archive-tasks-stop")
                    }
                    Button(busy ? "처리 중" : "취소", action: close)
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .accessibilityIdentifier("archive-tasks-cancel")
                }
                .disabled(busy)
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, AgentFlowSpace.u5)
        }
        .screenBackground(palette)
        .interactiveDismissDisabled(busy)
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .presentationCornerRadius(AgentFlowRadius.xl2)
    }

    private func row(_ task: WorkTask, _ palette: AgentFlowPalette) -> some View {
        let note = [task.detail, task.elapsedLabel(now: Date())].compactMap { $0 }.joined(separator: " · ")
        return HStack(spacing: AgentFlowSpace.u2) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(task.title)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                if !note.isEmpty {
                    Text(note)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                }
            }
            Spacer(minLength: 0)
            StatusPill(text: task.status.label, tone: task.status.tone)
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("archive-task-\(task.id)")
    }
}
