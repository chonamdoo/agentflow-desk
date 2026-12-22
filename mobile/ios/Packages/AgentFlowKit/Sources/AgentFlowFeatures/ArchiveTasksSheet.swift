import AgentFlowDesignSystem
import AgentFlowDomain
import Observation
import SwiftUI

@MainActor
@Observable
final class SessionArchiving {
    struct Prompt: Identifiable, Equatable {
        let id: String
        let tasks: [WorkTask]
        let stopFailed: Bool

        var title: String {
            stopFailed ? "작업 \(tasks.count)개를 멈추지 못했어요" : "끝나지 않은 작업이 \(tasks.count)개 있어요"
        }

        var detail: String {
            guard stopFailed else { return "작업을 어떻게 할지 골라 주세요." }
            return tasks.allSatisfy(\.startIsUnknown)
                ? "시작됐는지 확인하지 못한 작업이에요. 그래서 대화를 아직 보관하지 않았어요."
                : "멈췄는지 확인하지 못한 작업이에요. 그래서 대화를 아직 보관하지 않았어요."
        }

        var keepLabel: String {
            guard stopFailed else { return "작업은 계속하고 보관하기" }
            return tasks.count == 1 ? "이 작업은 두고 보관하기" : "이 작업들은 두고 보관하기"
        }

        func note(after choice: OpenTasksChoice) -> String {
            switch choice {
            case .stop: "작업 \(tasks.count)개를 모두 멈췄어요. 바뀐 파일은 남아 있어요."
            case .keep where stopFailed: "확인하지 못한 작업 \(tasks.count)개는 그대로 뒀어요."
            case .keep: "작업 \(tasks.count)개는 계속하고 있어요. 확인할 일이 생기면 확인 화면에 나와요."
            }
        }
    }

    let action = WorkspaceAction()
    var prompt: Prompt?

    func archive(
        _ session: ProjectSessionSummary,
        choice: OpenTasksChoice?,
        connection: ConnectionStore,
        success: @escaping @MainActor (_ outcome: SessionArchiveOutcome, _ tasksNote: String?) -> Void
    ) {
        let asked = prompt
        action.runResult(connection, operation: { try await $0.archive(session, openTasks: choice) }, success: { [weak self] attempt in
            switch attempt {
            case .openTasks(let tasks):
                self?.prompt = Prompt(id: session.id, tasks: tasks, stopFailed: choice == .stop)
            case .archived(let outcome):
                self?.prompt = nil
                success(outcome, choice.flatMap { asked?.note(after: $0) })
            }
        })
    }
}

struct ArchiveTasksSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let prompt: SessionArchiving.Prompt
    let busy: Bool
    let failure: String?
    let choose: (OpenTasksChoice) -> Void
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
