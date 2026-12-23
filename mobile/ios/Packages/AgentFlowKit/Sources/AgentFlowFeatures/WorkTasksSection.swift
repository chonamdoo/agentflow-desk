import AgentFlowDesignSystem
import AgentFlowDomain
import Observation
import SwiftUI

enum WorkTasksFailure: Equatable {
    case refused
    case failed(String)

    init(_ error: any Error) {
        let failure = error as? DomainError
        if failure?.isPermissionRefusal == true {
            self = .refused
        } else if case .transportFailure = failure {
            self = .failed("연결이 끊겼습니다. 다시 불러오세요.")
        } else {
            self = .failed(UserFacingCopy.errorMessageKo(error))
        }
    }
}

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
    private(set) var loadError: String?
    private(set) var isRefused = false
    private(set) var detail: WorkTaskDetail?
    private(set) var detailError: String?
    private(set) var answeringRequestId: String?
    private(set) var answeredRequestId: String?
    private(set) var answerError: String?
    private(set) var plans: [WorkPlan] = []

    var readFailure: WorkTasksFailure? {
        isRefused ? .refused : loadError.map(WorkTasksFailure.failed)
    }

    private(set) var binding: Binding?
    @ObservationIgnored private var repository: (any WorkTasksRepository)?
    @ObservationIgnored private var viewingSessionId: String?
    @ObservationIgnored private var seenPmAnswers: Int?
    @ObservationIgnored private var loading: Task<Void, Never>?
    @ObservationIgnored private var detailLoading: Task<Void, Never>?
    @ObservationIgnored private var plansLoading: Task<Void, Never>?
    @ObservationIgnored private var detailKey: DetailKey?
    @ObservationIgnored private var plansRevision: String?

    private struct DetailKey: Equatable {
        let taskId: String
        let requestId: String?
    }

    func board(for binding: Binding) -> WorkTaskBoard? {
        self.binding == binding ? board : nil
    }

    func bind(_ next: Binding?, repository: (any WorkTasksRepository)?, viewing sessionId: String) {
        viewingSessionId = sessionId
        self.repository = repository
        if next != binding {
            loading?.cancel()
            binding = next
            seenPmAnswers = nil
            clear()
        } else if let board {
            show(board, notice: nil)
        }
        refresh()
    }

    func receive(sessionId: String, revision: String?) {
        guard sessionId == binding?.pmSessionId, revision == nil || revision != board?.revision else { return }
        refresh()
    }

    func refresh() { load(notice: nil) }

    private func load(notice: String?) {
        guard let current = binding, let repository else { return }
        loading?.cancel()
        loading = Task { [weak self] in
            do {
                let loaded = try await repository.workTasks(sessionId: current.pmSessionId)
                guard let self, !Task.isCancelled, self.binding == current else { return }
                if let loaded {
                    self.loadError = nil
                    self.show(loaded, notice: notice)
                } else {
                    self.clear()
                }
            } catch {
                guard let self, !Task.isCancelled, self.binding == current else { return }
                self.failed(error)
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
                let message = UserFacingCopy.errorMessageKo(error)
                if case .serverRefused = error as? DomainError {
                    self.load(notice: message)
                } else {
                    self.errorMessage = message
                }
            }
        }
    }

    func reloadDetail() {
        detailKey = nil
        if let board { loadDetail(board) }
    }

    func answer(_ task: WorkTask, requestId: String, with answer: WorkTaskAnswer, onSettled: @escaping @MainActor () -> Void) {
        guard let current = binding, let repository, let taskSessionId = task.sessionId,
              answeringRequestId == nil, answeredRequestId != requestId else { return }
        answeringRequestId = requestId
        answerError = nil
        Task { [weak self] in
            var failure: (any Error)?
            do {
                try await repository.answerWorkTask(taskSessionId: taskSessionId, requestId: requestId, answer: answer)
            } catch {
                failure = error
            }
            guard let self, self.binding == current else { return }
            self.answeringRequestId = nil
            if let failure {
                self.answerError = UserFacingCopy.errorMessageKo(failure)
            } else {
                self.answeredRequestId = requestId
            }
            self.refresh()
            onSettled()
        }
    }

    private func failed(_ error: any Error) {
        switch WorkTasksFailure(error) {
        case .refused:
            clear()
            isRefused = true
        case .failed(let message):
            loadError = message
        }
    }

    private func loadDetail(_ board: WorkTaskBoard) {
        guard let current = binding, let repository else { return }
        let task = board.tasks.first { $0.sessionId != nil && $0.sessionId == viewingSessionId }
            .flatMap { $0.request != nil || $0.status == .done ? $0 : nil }
        let key = task.map { DetailKey(taskId: $0.id, requestId: $0.request?.id) }
        guard key != detailKey else { return }
        detailLoading?.cancel()
        detailKey = key
        detail = nil
        detailError = nil
        answerError = nil
        guard let key else { return }
        detailLoading = Task { [weak self] in
            do {
                let loaded = try await repository.workTaskDetail(sessionId: current.pmSessionId, taskId: key.taskId)
                guard let self, self.binding == current, self.detailKey == key else { return }
                self.detail = loaded
            } catch {
                guard let self, !Task.isCancelled, self.binding == current, self.detailKey == key else { return }
                self.detailError = UserFacingCopy.errorMessageKo(error)
            }
        }
    }

    private func loadPlans(_ board: WorkTaskBoard) {
        guard let current = binding, let repository else { return }
        let batches = Set(board.planned.compactMap(\.batchId))
        guard !batches.isEmpty else {
            plansLoading?.cancel()
            plansRevision = nil
            plans = []
            return
        }
        guard plansRevision != board.revision else { return }
        plansLoading?.cancel()
        plansRevision = board.revision
        plansLoading = Task { [weak self] in
            let loaded = (try? await repository.proposedWorkPlans(projectId: board.projectId)) ?? []
            guard let self, !Task.isCancelled, self.binding == current, self.plansRevision == board.revision else { return }
            self.plans = loaded.filter { batches.contains($0.batchId) }
        }
    }

    private func clear() {
        detailLoading?.cancel()
        plansLoading?.cancel()
        detailKey = nil
        plansRevision = nil
        isRefused = false
        detail = nil
        detailError = nil
        answeringRequestId = nil
        answeredRequestId = nil
        answerError = nil
        plans = []
        board = nil
        unreadPmAnswers = 0
        resumingTaskId = nil
        errorMessage = nil
        loadError = nil
    }

    private func show(_ next: WorkTaskBoard, notice: String?) {
        let seen = viewingSessionId == next.sessionId ? next.pmAnswerCount : seenPmAnswers ?? next.pmAnswerCount
        seenPmAnswers = seen
        board = next
        unreadPmAnswers = max(0, next.pmAnswerCount - seen)
        errorMessage = notice
        isRefused = false
        loadDetail(next)
        loadPlans(next)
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

struct WorkTasksUnavailable: View {
    let failure: WorkTasksFailure?
    let reload: () -> Void

    init(failure: WorkTasksFailure?, reload: @escaping () -> Void) {
        self.failure = failure
        self.reload = reload
    }

    init(model: WorkTasksModel) {
        self.init(failure: model.readFailure, reload: { model.refresh() })
    }

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if failure == .refused {
                InlineNotice(title: "작업을 볼 수 없어요", detail: "이 휴대폰에는 이 프로젝트의 작업을 볼 권한이 없어요.")
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("work-tasks-refused")
            } else if case .failed(let message)? = failure {
                InlineNotice(title: "작업을 불러오지 못했어요", detail: message)
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("work-tasks-failed")
                Button("다시 불러오기", action: reload)
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .accessibilityIdentifier("work-tasks-retry")
            }
        }
    }
}

struct WorkTasksStrip: View {
    @Environment(\.colorScheme) private var colorScheme
    let ui: WorkTasksUi
    let board: WorkTaskBoard
    let currentSessionId: String
    let resumeBlockedReason: String?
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
                        ui: ui, board: board, currentSessionId: currentSessionId, resumeBlockedReason: resumeBlockedReason,
                        close: { isOpen = false }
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
    let resumeBlockedReason: String?
    let close: () -> Void
    @State private var doneToggled = false

    static func resumeBlockedReason(sessionScope: MobileScope?, estopActive: Bool, hostMode: HostMode?) -> String? {
        if estopActive { return "전체 정지 중에는 이어서 할 수 없습니다." }
        if hostMode == .quarantine || hostMode == .adopting { return "호스트 점검 중에는 이어서 할 수 없습니다." }
        if sessionScope == .readonly { return "보기 전용으로 연결된 기기에서는 이어서 할 수 없습니다." }
        return nil
    }

    private var showsDone: Bool { board.active.isEmpty != doneToggled }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        TimelineView(.periodic(from: .now, by: 30)) { context in
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                Text(board.summary)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg2)
                WorkTasksUnavailable(model: ui.model)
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
                if !board.planned.isEmpty { ProposedPlan(tasks: board.planned, plans: ui.model.plans) }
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
            if task.canResume {
                WorkTaskResumeButton(
                    model: ui.model, task: task, blockedReason: resumeBlockedReason, identifier: "work-task-resume-\(task.id)"
                )
            }
        }
    }
}

private struct WorkTaskResumeButton: View {
    let model: WorkTasksModel
    let task: WorkTask
    let blockedReason: String?
    let identifier: String
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            Button(model.resumingTaskId == task.id ? "시작하는 중" : "이어서") { model.resume(task) }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(model.resumingTaskId != nil || blockedReason != nil)
                .accessibilityIdentifier(identifier)
            if let blockedReason {
                Text(blockedReason)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(AgentFlowPalette.resolved(for: colorScheme).fg2)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("\(identifier)-reason")
            }
        }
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
    let resumeBlockedReason: String?
    let blockedReason: String?
    let onSettled: @MainActor () -> Void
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
                if task.canResume {
                    WorkTaskResumeButton(
                        model: ui.model, task: task, blockedReason: resumeBlockedReason, identifier: "assigned-work-task-resume"
                    )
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
            let detail = ui.model.detail.flatMap { $0.taskId == task.id && $0.requestId == task.request?.id ? $0 : nil }
            if let context = detail?.context {
                Text(context)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let request = task.request {
                review(request, detail: detail, palette: palette)
            } else if let outcome = detail?.outcome {
                WorkTaskOutcomeCard(outcome: outcome)
            }
        }
    }

    @ViewBuilder
    private func review(_ request: WorkTaskRequest, detail: WorkTaskDetail?, palette: AgentFlowPalette) -> some View {
        if let item = request.question {
            if case .send(let send) = detail?.review {
                WorkSendFacts(send: send)
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()
            }
            question(item)
        } else if let message = ui.model.detailError {
            InlineNotice(title: "내용을 불러오지 못했어요", detail: message)
            Button("다시 불러오기") { ui.model.reloadDetail() }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .accessibilityIdentifier("work-task-detail-retry")
        } else if detail == nil {
            Text("내용을 불러오는 중")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
        } else if let review = detail?.review {
            WorkTaskReviewCard(
                title: request.title,
                review: review,
                blockedReason: blockedReason,
                isSending: ui.model.answeringRequestId == request.id,
                isSent: ui.model.answeredRequestId == request.id,
                errorMessage: ui.model.answerError,
                answer: { ui.model.answer(task, requestId: request.id, with: $0, onSettled: onSettled) }
            )
            .id(request.id)
        } else {
            InlineNotice(title: request.title, detail: "내용을 보고 정해야 해요. 휴대폰에서는 이 내용을 보여 줄 수 없어요.")
                .accessibilityIdentifier("work-task-review-unshown")
        }
    }
}
