import AgentFlowDesignSystem
import AgentFlowDomain
import Observation
import SwiftUI

@MainActor
@Observable
final class WorkTasksModel {
    struct Binding: Equatable {
        let contextKey: String
        let pmSessionId: String
    }

    private(set) var board: WorkTaskBoard?
    private(set) var unreadPmAnswers = 0
    private(set) var resumingTaskId: String?
    private(set) var errorMessage: String?

    @ObservationIgnored private(set) var binding: Binding?
    @ObservationIgnored private var repository: (any WorkTasksRepository)?
    @ObservationIgnored private var viewingPm = false
    @ObservationIgnored private var seenPmAnswers: Int?
    @ObservationIgnored private var loading: Task<Void, Never>?

    func board(for binding: Binding) -> WorkTaskBoard? {
        self.binding == binding ? board : nil
    }

    func bind(_ next: Binding?, repository: (any WorkTasksRepository)?, viewingPm: Bool) {
        self.viewingPm = viewingPm
        self.repository = repository
        if next != binding {
            loading?.cancel()
            binding = next
            seenPmAnswers = nil
            clear()
        } else if let board {
            show(board)
        }
        refresh()
    }

    func receive(sessionId: String, revision: String?) {
        guard sessionId == binding?.pmSessionId, revision == nil || revision != board?.revision else { return }
        refresh()
    }

    func refresh() {
        guard let current = binding, let repository else { return }
        loading?.cancel()
        loading = Task { [weak self] in
            do {
                let loaded = try await repository.workTasks(sessionId: current.pmSessionId)
                guard let self, !Task.isCancelled, self.binding == current else { return }
                if let loaded { self.show(loaded) } else { self.clear() }
            } catch {
                guard let self, !Task.isCancelled, self.binding == current else { return }
                self.errorMessage = UserFacingCopy.errorMessageKo(error)
            }
        }
    }

    func resume(_ task: WorkTask) {
        guard let current = binding, let repository, task.canResume, resumingTaskId == nil else { return }
        resumingTaskId = task.id
        errorMessage = nil
        Task { [weak self] in
            do {
                try await repository.resumeWorkTask(sessionId: current.pmSessionId, taskId: task.id)
                guard let self, self.binding == current else { return }
                self.resumingTaskId = nil
                self.refresh()
            } catch {
                guard let self, self.binding == current else { return }
                self.resumingTaskId = nil
                self.errorMessage = UserFacingCopy.errorMessageKo(error)
            }
        }
    }

    private func clear() {
        board = nil
        unreadPmAnswers = 0
        resumingTaskId = nil
        errorMessage = nil
    }

    private func show(_ next: WorkTaskBoard) {
        let seen = viewingPm ? next.pmAnswerCount : seenPmAnswers ?? next.pmAnswerCount
        seenPmAnswers = seen
        board = next
        unreadPmAnswers = max(0, next.pmAnswerCount - seen)
        errorMessage = nil
    }
}

struct WorkTasksUi {
    let model: WorkTasksModel
    let repository: any WorkTasksRepository
    let contextKey: String
    let openTask: (_ task: WorkTask, _ sessionId: String) -> Void
    let openPm: (_ pmSessionId: String) -> Void

    func binding(pmSessionId: String) -> WorkTasksModel.Binding {
        .init(contextKey: contextKey, pmSessionId: pmSessionId)
    }
}

private struct WorkTaskDot: View {
    @Environment(\.colorScheme) private var colorScheme
    let tone: StatusTone

    var body: some View {
        Circle()
            .fill(AgentFlowPalette.resolved(for: colorScheme).color(for: tone))
            .frame(width: AgentFlowSpace.u2, height: AgentFlowSpace.u2)
            .accessibilityHidden(true)
    }
}

struct WorkTasksStrip: View {
    @Environment(\.colorScheme) private var colorScheme
    let ui: WorkTasksUi
    let board: WorkTaskBoard
    let currentSessionId: String
    let canWrite: Bool
    @State private var isOpen = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        Button { isOpen = true } label: {
            HStack(spacing: AgentFlowSpace.u2) {
                WorkTaskDot(tone: board.stripStatus.tone)
                Text(board.stripLabel)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Image(systemName: "chevron.up")
                    .font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold))
                    .foregroundStyle(palette.fg2)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.controlMinHeight)
            .background(shape.fill(palette.s1))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            .contentShape(shape)
        }
        .buttonStyle(TactileCardButtonStyle())
        .accessibilityHint("작업 보기")
        .accessibilityIdentifier("work-tasks-strip")
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.vertical, AgentFlowSpace.u1)
        .sheet(isPresented: $isOpen) {
            NavigationStack {
                ScrollView {
                    WorkTaskList(
                        ui: ui, board: board, currentSessionId: currentSessionId, canWrite: canWrite, close: { isOpen = false }
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.vertical, AgentFlowSpace.u3)
                }
                .screenBackground(palette)
                .navigationTitle("작업")
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button("닫기") { isOpen = false } }
                }
            }
            .accessibilityIdentifier("work-tasks-sheet")
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
            .presentationCornerRadius(AgentFlowRadius.xl2)
        }
    }
}

struct WorkTaskList: View {
    @Environment(\.colorScheme) private var colorScheme
    let ui: WorkTasksUi
    let board: WorkTaskBoard
    let currentSessionId: String
    let canWrite: Bool
    let close: () -> Void
    @State private var doneToggled = false

    private var showsDone: Bool { board.active.isEmpty != doneToggled }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        TimelineView(.periodic(from: .now, by: 30)) { context in
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                Text(board.summary)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg2)
                if let message = ui.model.errorMessage {
                    InlineNotice(title: "작업을 확인해 주세요", detail: message)
                }
                WorkTaskRow(
                    title: "PM 대화",
                    note: ui.model.unreadPmAnswers > 0 ? "새 답 \(ui.model.unreadPmAnswers)개가 있어요" : "일을 나누고 결과를 모아요",
                    tone: nil,
                    trailing: "",
                    isSelected: board.sessionId == currentSessionId,
                    open: { close(); ui.openPm(board.sessionId) }
                )
                .accessibilityIdentifier("work-tasks-pm")
                rows(board.active, now: context.date)
                if !board.waiting.isEmpty {
                    SectionHeading(text: "기다리는 작업 \(board.waiting.count)")
                        .padding(.vertical, AgentFlowSpace.u2)
                    rows(board.waiting, now: context.date)
                }
                if !board.done.isEmpty {
                    Button("끝난 작업 \(board.done.count) \(showsDone ? "접기" : "보기")") { doneToggled.toggle() }
                        .font(AgentFlowFont.ui.weight(.medium))
                        .foregroundStyle(palette.accent)
                        .frame(minHeight: AgentFlowLayout.controlMinHeight)
                        .accessibilityIdentifier("work-tasks-done-toggle")
                    if showsDone { rows(board.done, now: context.date) }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func rows(_ tasks: [WorkTask], now: Date) -> some View {
        ForEach(tasks) { task in
            WorkTaskRow(
                title: task.title,
                note: task.note,
                tone: task.status.tone,
                trailing: [task.progressLabel, task.elapsedLabel(now: now)].compactMap { $0 }.joined(separator: " "),
                isSelected: task.sessionId == currentSessionId,
                open: task.sessionId.map { sessionId in { close(); ui.openTask(task, sessionId) } }
            )
            .accessibilityIdentifier("work-task-\(task.id)")
            if task.canResume && canWrite {
                WorkTaskResumeButton(model: ui.model, task: task)
                    .accessibilityIdentifier("work-task-resume-\(task.id)")
            }
        }
    }
}

private struct WorkTaskResumeButton: View {
    let model: WorkTasksModel
    let task: WorkTask

    var body: some View {
        Button(model.resumingTaskId == task.id ? "시작하는 중" : "이어서") { model.resume(task) }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .disabled(model.resumingTaskId != nil)
    }
}

private struct WorkTaskRow: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    let note: String
    let tone: StatusTone?
    let trailing: String
    let isSelected: Bool
    let open: (() -> Void)?

    var body: some View {
        if let open {
            Button(action: open) { label }
                .buttonStyle(TactileCardButtonStyle())
                .accessibilityAddTraits(isSelected ? .isSelected : [])
        } else {
            label.accessibilityElement(children: .combine)
        }
    }

    private var label: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        return HStack(spacing: AgentFlowSpace.u2_5) {
            if let tone { WorkTaskDot(tone: tone) }
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(title)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                Text(note)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                    .lineLimit(2)
            }
            .multilineTextAlignment(.leading)
            Spacer(minLength: 0)
            if !trailing.isEmpty {
                Text(trailing)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
            }
        }
        .padding(AgentFlowSpace.u2)
        .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.controlMinHeight, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .fill(isSelected ? palette.s2 : .clear)
        )
        .contentShape(Rectangle())
    }
}

struct AssignedWorkTask<Question: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    let ui: WorkTasksUi
    let board: WorkTaskBoard
    let task: WorkTask
    let canWrite: Bool
    @ViewBuilder let question: (SessionUserQuestion) -> Question

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Button { ui.openPm(board.sessionId) } label: {
                Label("PM 대화로 돌아가기", systemImage: "arrow.left")
                    .font(AgentFlowFont.ui.weight(.medium))
                    .foregroundStyle(palette.accent)
                    .frame(minHeight: AgentFlowLayout.controlMinHeight)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("work-task-back-to-pm")
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                HStack(spacing: AgentFlowSpace.u2) {
                    Text(task.title)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Spacer(minLength: 0)
                    StatusPill(text: task.status.label, tone: task.status.tone)
                }
                Text(task.note)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                if task.canResume && canWrite {
                    WorkTaskResumeButton(model: ui.model, task: task)
                        .accessibilityIdentifier("assigned-work-task-resume")
                }
                if let message = ui.model.errorMessage {
                    InlineNotice(title: "작업을 확인해 주세요", detail: message)
                }
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .agentFlowCard()
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("assigned-work-task")
            if let request = task.request {
                if let item = request.question {
                    question(item)
                } else {
                    InlineNotice(title: request.title, detail: "내용을 보고 정해야 해요. Mac의 작업 패널에서 확인해 주세요.")
                        .accessibilityIdentifier("work-task-review-on-mac")
                }
            }
        }
    }
}
