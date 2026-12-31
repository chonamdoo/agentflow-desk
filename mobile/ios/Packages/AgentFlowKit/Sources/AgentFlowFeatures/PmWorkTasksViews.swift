import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct PmWorkTasksListView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Bindable var model: PmWorkTasksViewModel
    let showsHeader: Bool
    let isCompactTouch: Bool
    let activeTaskSessionId: String?
    let onSelectTask: (PmWorkTask) -> Void
    var onRetry: (() -> Void)? = nil

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: 0) {
            if showsHeader {
                HStack(spacing: AgentFlowSpace.u2) {
                    Text("작업 목록")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Spacer(minLength: 0)
                    Text("\(model.tasks.count)")
                        .font(AgentFlowFont.xxs.monospacedDigit())
                        .foregroundStyle(palette.fg3)
                }
                .padding(.bottom, AgentFlowSpace.u2)
            }

            filterBar(palette: palette)
                .padding(.bottom, AgentFlowSpace.u2)
                .overlay(alignment: .bottom) {
                    Rectangle()
                        .fill(palette.line)
                        .frame(height: AgentFlowBorder.hairline)
                }

            if let loadError = model.loadError {
                NaraNote(
                    message: model.loadFailureKind == .offline ? "연결이 끊겨 작업 목록을 불러오지 못했어요" : "작업 목록을 불러오지 못했어요",
                    reason: model.loadFailureKind == .offline ? nil : loadError,
                    tone: model.loadFailureKind == .offline ? .neutral : .failed,
                    actionTitle: (model.canRetryLoad && onRetry != nil) ? NaraCopy.retryAction : nil,
                    actionIdentifier: "pm-work-tasks-retry",
                    onAction: model.canRetryLoad ? onRetry : nil
                )
                .padding(.vertical, AgentFlowSpace.u2)
                .accessibilityIdentifier("pm-work-tasks-load-error")
            }

            if let actionError = model.actionError {
                NaraNote(message: actionError, tone: .failed)
                    .padding(.vertical, AgentFlowSpace.u2)
            }

            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(model.filteredTasks) { task in
                    taskRow(task, palette: palette)
                    Rectangle()
                        .fill(palette.line)
                        .frame(height: AgentFlowBorder.hairline)
                }
            }
        }
        .accessibilityIdentifier("pm-work-tasks-panel")
    }

    private func filterBar(palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u1) {
            filterButton(.all, label: "전체 \(model.tasks.count)", palette: palette)
            filterButton(.needsReview, label: "확인 필요 \(model.needsReviewCount)", palette: palette)
            filterButton(.running, label: "진행 중 \(model.runningCount)", palette: palette)
            Spacer(minLength: 0)
        }
    }

    private func filterButton(_ filter: PmWorkTaskFilter, label: String, palette: AgentFlowPalette) -> some View {
        let selected = model.filter == filter
        return Button {
            model.filter = filter
        } label: {
            Text(label)
                .font(AgentFlowFont.xxs.weight(selected ? .semibold : .medium).monospacedDigit())
                .foregroundStyle(selected ? palette.fg : palette.fg3)
                .padding(.horizontal, AgentFlowSpace.u2)
                .frame(minHeight: isCompactTouch ? 44 : 28)
                .background(Capsule().fill(selected ? palette.sel : Color.clear))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? [.isSelected] : [])
        .accessibilityIdentifier("pm-work-tasks-filter-\(filter.rawValue)")
    }

    private func taskRow(_ task: PmWorkTask, palette: AgentFlowPalette) -> some View {
        let isActive = activeTaskSessionId != nil && task.sessionId == activeTaskSessionId
        let tone = PmWorkTasksCopy.statusTone(task.status)
        let meta = metaParts(task)
        return Button {
            onSelectTask(task)
        } label: {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                    Text(task.title)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                    Spacer(minLength: 0)
                    Text(task.statusLabelKo)
                        .font(AgentFlowFont.xxs.weight(.medium))
                        .foregroundStyle(statusColor(tone, palette: palette))
                        .fixedSize()
                        .accessibilityIdentifier("pm-work-task-status-\(task.id)")
                }
                if !meta.isEmpty {
                    Text(meta)
                        .font(AgentFlowFont.xxs.monospacedDigit())
                        .foregroundStyle(palette.fg3)
                        .lineLimit(2)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u1_5)
            .padding(.vertical, isCompactTouch ? AgentFlowSpace.u3 : AgentFlowSpace.u2_5)
            .frame(maxWidth: .infinity, minHeight: isCompactTouch ? 44 : 0, alignment: .leading)
            .background(isActive ? palette.sel : Color.clear)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("pm-work-task-row-\(task.id)")
    }

    private func metaParts(_ task: PmWorkTask) -> String {
        var parts: [String] = []
        if let provider = task.provider, !provider.isEmpty {
            parts.append(provider)
        }
        if let todo = task.todo {
            parts.append("할 일 \(todo.done)/\(todo.total)")
        }
        if let elapsed = PmWorkTasksCopy.elapsedText(task.elapsedMs) {
            parts.append(elapsed)
        }
        return parts.joined(separator: " · ")
    }

    private func statusColor(_ tone: StatusTone, palette: AgentFlowPalette) -> Color {
        switch tone {
        case .needs: return palette.amb
        case .running: return palette.fg
        case .done: return palette.done
        case .failed: return palette.failed
        default: return palette.fg3
        }
    }
}

struct PmWorkTasksMobileTriggerBar: View {
    @Environment(\.colorScheme) private var colorScheme
    let count: Int
    let action: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack {
            Spacer(minLength: 0)
            Button(action: action) {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Text("작업 \(count)")
                        .font(AgentFlowFont.ui.weight(.medium).monospacedDigit())
                        .foregroundStyle(palette.fg)
                }
                .padding(.horizontal, AgentFlowSpace.u3_5)
                .frame(minHeight: 44)
                .background(Capsule().fill(palette.lift))
                .overlay(Capsule().strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("pm-work-tasks-mobile-trigger")
            Spacer(minLength: 0)
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.top, AgentFlowSpace.u1_5)
    }
}

struct PmWorkTaskBackBar: View {
    @Environment(\.colorScheme) private var colorScheme
    let task: PmWorkTask?
    let unreadCount: Int
    let canMutate: Bool
    let isBusy: Bool
    let onBackToPm: () -> Void
    let onPause: () -> Void
    let onResume: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: AgentFlowSpace.u2) {
            Button(action: onBackToPm) {
                HStack(spacing: AgentFlowSpace.u1) {
                    Image(systemName: "chevron.left")
                        .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                    Text("PM 대화")
                        .font(AgentFlowFont.xxs.weight(.medium))
                    if unreadCount > 0 {
                        Text("+\(unreadCount)")
                            .font(AgentFlowFont.xxxs.monospacedDigit())
                            .foregroundStyle(palette.actionInk)
                            .padding(.horizontal, AgentFlowSpace.u1_5)
                            .frame(minWidth: 18, minHeight: 18)
                            .background(Capsule().fill(palette.action))
                            .accessibilityIdentifier("work-task-back-to-pm-count")
                    }
                }
                .foregroundStyle(palette.fg2)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("work-task-back-to-pm")

            if let task {
                Text(task.statusLabelKo)
                    .font(AgentFlowFont.xxs.weight(.medium))
                    .foregroundStyle(statusColor(PmWorkTasksCopy.statusTone(task.status), palette: palette))
                    .accessibilityIdentifier("pm-work-task-status-\(task.id)")
            }

            Spacer(minLength: 0)

            if let task, task.canPause || task.canResume {
                Menu {
                    if task.canPause {
                        Button("멈추기", action: onPause)
                            .disabled(!canMutate || isBusy)
                    }
                    if task.canResume {
                        Button("이어 가기", action: onResume)
                            .disabled(!canMutate || isBusy)
                    }
                } label: {
                    Image(systemName: "ellipsis")
                        .foregroundStyle(palette.fg2)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .disabled(!canMutate || isBusy)
                .accessibilityLabel("작업 관리")
                .accessibilityIdentifier("pm-task-more-\(task.id)")
            }
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u1_5)
        .background(palette.bg)
        .overlay(alignment: .bottom) {
            Rectangle()
                .fill(palette.line)
                .frame(height: AgentFlowBorder.hairline)
        }
    }

    private func statusColor(_ tone: StatusTone, palette: AgentFlowPalette) -> Color {
        switch tone {
        case .needs: return palette.amb
        case .running: return palette.fg
        case .done: return palette.done
        case .failed: return palette.failed
        default: return palette.fg3
        }
    }
}

struct PmWorkTaskTodoSummaryBar: View {
    @Environment(\.colorScheme) private var colorScheme
    let todo: PmWorkTaskTodoProgress
    let taskId: String

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let ratio: Double = todo.total > 0 ? min(1, max(0, Double(todo.done) / Double(todo.total))) : 0
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            HStack {
                Text("할 일")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                Spacer(minLength: 0)
                Text("\(todo.done)/\(todo.total)")
                    .font(AgentFlowFont.xxs.monospacedDigit())
                    .foregroundStyle(palette.fg3)
            }
            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule()
                        .fill(palette.s3)
                    Capsule()
                        .fill(palette.fg)
                        .frame(width: geo.size.width * ratio)
                }
            }
            .frame(height: 4)
        }
        .padding(.vertical, AgentFlowSpace.u1)
        .accessibilityIdentifier("pm-work-task-todos-\(taskId)")
    }
}

private struct PmWorkTaskPreviewPayload: Identifiable, Sendable, Equatable {
    let id: String
    let title: String
    let format: String
    let content: String
}

struct PmWorkTaskContentPreview: View {
    @Environment(\.colorScheme) private var colorScheme
    let format: String
    let content: String
    let maxHeight: CGFloat?
    var onExpand: (() -> Void)? = nil

    private var normalizedFormat: String {
        let trimmed = format.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return trimmed.isEmpty ? "markdown" : trimmed
    }

    private var formatLabel: String? {
        switch normalizedFormat {
        case "html": return "HTML 원문"
        case "svg": return "SVG 원문"
        case "markdown": return nil
        default: return "\(normalizedFormat.uppercased()) 원문"
        }
    }

    private var trimmedContent: String {
        content.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            if formatLabel != nil || (onExpand != nil && !trimmedContent.isEmpty) {
                HStack(spacing: AgentFlowSpace.u2) {
                    if let formatLabel {
                        Text("\(formatLabel) · 스크립트와 외부 자료는 실행하지 않아요")
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                    }
                    Spacer(minLength: 0)
                    if let onExpand, !trimmedContent.isEmpty {
                        Button("크게 보기", action: onExpand)
                            .font(AgentFlowFont.xxs.weight(.medium))
                            .foregroundStyle(palette.fg2)
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("pm-work-task-content-expand")
                    }
                }
            }

            if trimmedContent.isEmpty {
                NaraNote(message: "확인할 내용이 없어요.", tone: .neutral)
            } else {
                contentContainer(palette: palette)
                    .padding(AgentFlowSpace.u2_5)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(shape.fill(palette.sunk))
                    .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            }
        }
    }

    @ViewBuilder
    private func contentContainer(palette: AgentFlowPalette) -> some View {
        let body = Group {
            if normalizedFormat == "markdown" {
                MarkdownText(content, font: AgentFlowFont.ui, color: palette.fg)
                    .textSelection(.enabled)
            } else {
                Text(verbatim: content)
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        if let maxHeight {
            ScrollView {
                body
            }
            .frame(maxHeight: maxHeight)
        } else {
            body
        }
    }
}

struct PmWorkTaskRequestCard: View {
    static func canConfirmChoice(option: PmWorkTaskChoiceOption?) -> Bool {
        guard let option else { return false }
        return !option.content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    static func canConfirmApproval(content: String) -> Bool {
        !content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    @Environment(\.colorScheme) private var colorScheme
    let task: PmWorkTask
    let request: PmWorkTaskRequestDetail
    let canMutate: Bool
    let isBusy: Bool
    let onApproveDecision: (ApprovalResolution, String?) -> Void
    let onAnswerQuestion: (SessionQuestionResponse) -> Void

    @State private var selectedOptionId: String = ""
    @State private var textDraft: String = ""
    @State private var showFeedbackField = false
    @State private var previewingContent: PmWorkTaskPreviewPayload?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                Text(request.title)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: 0)
                Text(badgeLabel)
                    .font(AgentFlowFont.xxs.weight(.medium))
                    .foregroundStyle(request.type == .send ? palette.amb : palette.fg3)
            }

            switch (request.type, request.content) {
            case (.send, .send(let send)):
                OutboundSendPreviewCard(preview: send.toOutboundSendPreview(payloadSha256: request.id))
                HStack(spacing: AgentFlowSpace.u2) {
                    Button(isBusy ? "처리 중..." : "발송 승인") {
                        onApproveDecision(.approve, nil)
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .disabled(!canMutate || isBusy)
                    .accessibilityIdentifier("pm-send-approve-\(task.id)")

                    Button("거절") {
                        let note = textDraft.trimmingCharacters(in: .whitespacesAndNewlines)
                        onApproveDecision(.deny, note.isEmpty ? nil : note)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(!canMutate || isBusy)
                    .accessibilityIdentifier("pm-send-deny-\(task.id)")
                }

            case (.sendCheck, .sendCheck(let send)):
                OutboundSendPreviewCard(preview: send.toOutboundSendPreview(payloadSha256: request.id))
                HStack(spacing: AgentFlowSpace.u2) {
                    Button("보내졌어요") {
                        if let payload = request.sendCheckAnswerResponse(sent: true) {
                            onAnswerQuestion(payload)
                        }
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .disabled(!canMutate || isBusy)
                    .accessibilityIdentifier("pm-send-check-sent-\(task.id)")

                    Button("보내지지 않았어요") {
                        if let payload = request.sendCheckAnswerResponse(sent: false) {
                            onAnswerQuestion(payload)
                        }
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(!canMutate || isBusy)
                    .accessibilityIdentifier("pm-send-check-not-sent-\(task.id)")
                }

            case (.result, .choice(let summary, let options)):
                if let summary, !summary.isEmpty {
                    Text(summary)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                }
                let selectedOption = effectiveSelectedOption(options)
                let canConfirm = Self.canConfirmChoice(option: selectedOption)
                VStack(spacing: AgentFlowSpace.u1_5) {
                    ForEach(options) { option in
                        let selected = selectedOption?.id == option.id
                        Button {
                            selectedOptionId = option.id
                        } label: {
                            HStack(spacing: AgentFlowSpace.u2) {
                                Image(systemName: selected ? "largecircle.fill.circle" : "circle")
                                    .foregroundStyle(palette.selectionMark(selected: selected))
                                Text(option.title)
                                    .font(AgentFlowFont.ui)
                                    .foregroundStyle(palette.fg)
                                Spacer(minLength: 0)
                                let fmt = option.format.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                                if !fmt.isEmpty && fmt != "markdown" {
                                    Text(fmt.uppercased())
                                        .font(AgentFlowFont.xxxs)
                                        .foregroundStyle(palette.fg3)
                                }
                            }
                            .padding(AgentFlowSpace.u2_5)
                            .background(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                    .fill(selected ? palette.sel : palette.s1)
                            )
                        }
                        .buttonStyle(.plain)
                        .disabled(!canMutate || isBusy)
                        .accessibilityIdentifier("pm-choice-option-\(task.id)-\(option.id)")
                    }
                }
                if let selectedOption {
                    PmWorkTaskContentPreview(
                        format: selectedOption.format,
                        content: selectedOption.content,
                        maxHeight: 220,
                        onExpand: {
                            previewingContent = PmWorkTaskPreviewPayload(
                                id: "\(request.id)-\(selectedOption.id)",
                                title: selectedOption.title,
                                format: selectedOption.format,
                                content: selectedOption.content
                            )
                        }
                    )
                    .accessibilityIdentifier("pm-choice-preview-\(task.id)")
                }
                if !canConfirm {
                    NaraNote(message: "선택한 안의 내용을 확인하지 못해 승인할 수 없어요.", tone: .neutral)
                }
                if showFeedbackField {
                    TextField("고칠 점을 적어 주세요", text: $textDraft, axis: .vertical)
                        .font(AgentFlowFont.ui)
                        .lineLimit(2...4)
                        .padding(AgentFlowSpace.u2)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(palette.sunk)
                        )
                        .disabled(!canMutate || isBusy)
                }
                HStack(spacing: AgentFlowSpace.u2) {
                    Button(isBusy ? "처리 중..." : "선택 승인") {
                        if let option = selectedOption,
                           canConfirm,
                           let payload = request.choiceAnswerResponse(optionId: option.id) {
                            onAnswerQuestion(payload)
                        }
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .disabled(!canMutate || isBusy || !canConfirm)
                    .accessibilityIdentifier("pm-choice-approve-\(task.id)")

                    Button("수정 요청") {
                        if showFeedbackField,
                           let payload = request.feedbackAnswerResponse(text: textDraft) {
                            onAnswerQuestion(payload)
                        } else {
                            showFeedbackField = true
                        }
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(!canMutate || isBusy)
                    .accessibilityIdentifier("pm-choice-revise-\(task.id)")
                }

            case (.result, .approval(let summary, let format, let content)):
                let canConfirm = Self.canConfirmApproval(content: content)
                if let summary, !summary.isEmpty {
                    Text(summary)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                }
                PmWorkTaskContentPreview(
                    format: format,
                    content: content,
                    maxHeight: 240,
                    onExpand: {
                        previewingContent = PmWorkTaskPreviewPayload(
                            id: "\(request.id)-approval",
                            title: request.title,
                            format: format,
                            content: content
                        )
                    }
                )
                .accessibilityIdentifier("pm-result-preview-\(task.id)")
                if !canConfirm {
                    NaraNote(message: "확인할 결과 내용이 없어 승인할 수 없어요.", tone: .neutral)
                }
                if showFeedbackField {
                    TextField("고칠 점을 적어 주세요", text: $textDraft, axis: .vertical)
                        .font(AgentFlowFont.ui)
                        .lineLimit(2...4)
                        .padding(AgentFlowSpace.u2)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(palette.sunk)
                        )
                        .disabled(!canMutate || isBusy)
                }
                HStack(spacing: AgentFlowSpace.u2) {
                    Button(isBusy ? "처리 중..." : "승인") {
                        guard canConfirm else { return }
                        onApproveDecision(.approve, nil)
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .disabled(!canMutate || isBusy || !canConfirm)
                    .accessibilityIdentifier("pm-result-approve-\(task.id)")

                    Button("수정 요청") {
                        if showFeedbackField {
                            let note = textDraft.trimmingCharacters(in: .whitespacesAndNewlines)
                            onApproveDecision(.deny, note.isEmpty ? nil : note)
                        } else {
                            showFeedbackField = true
                        }
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(!canMutate || isBusy)
                    .accessibilityIdentifier("pm-result-revise-\(task.id)")
                }

            case (.question, .question(let context)):
                if let context, !context.isEmpty {
                    Text(context)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                }
                if !request.options.isEmpty {
                    VStack(spacing: AgentFlowSpace.u1_5) {
                        ForEach(request.options) { option in
                            let selected = selectedOptionId == option.id
                            Button {
                                selectedOptionId = option.id
                                textDraft = ""
                            } label: {
                                HStack(spacing: AgentFlowSpace.u2) {
                                    Image(systemName: selected ? "largecircle.fill.circle" : "circle")
                                        .foregroundStyle(palette.selectionMark(selected: selected))
                                    Text(option.title)
                                        .font(AgentFlowFont.ui)
                                        .foregroundStyle(palette.fg)
                                    Spacer(minLength: 0)
                                }
                                .padding(AgentFlowSpace.u2)
                                .background(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .fill(selected ? palette.sel : palette.s1)
                                )
                            }
                            .buttonStyle(.plain)
                            .disabled(!canMutate || isBusy)
                        }
                    }
                }
                TextField("답을 입력해 주세요", text: $textDraft, axis: .vertical)
                    .font(AgentFlowFont.ui)
                    .lineLimit(1...4)
                    .padding(AgentFlowSpace.u2)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                            .fill(palette.sunk)
                    )
                    .disabled(!canMutate || isBusy)
                Button(isBusy ? "보내는 중..." : "답변 보내기") {
                    let typed = textDraft.trimmingCharacters(in: .whitespacesAndNewlines)
                    let value = typed.isEmpty ? selectedOptionId : typed
                    if let payload = request.questionAnswerResponse(text: value) {
                        onAnswerQuestion(payload)
                    }
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                .disabled(!canMutate || isBusy || (textDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && selectedOptionId.isEmpty))

            default:
                NaraNote(message: "이 요청 형식은 현재 앱에서 표시할 수 없어요.", tone: .neutral)
            }
        }
        .padding(AgentFlowSpace.u3)
        .background(shape.fill(palette.lift))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .accessibilityIdentifier("pm-task-decision-\(task.id)")
        .onChange(of: request.id) { _, _ in
            selectedOptionId = ""
            textDraft = ""
            showFeedbackField = false
            previewingContent = nil
        }
        .sheet(item: $previewingContent) { payload in
            let sheetPalette = AgentFlowPalette.resolved(for: colorScheme)
            NavigationStack {
                ScrollView {
                    PmWorkTaskContentPreview(
                        format: payload.format,
                        content: payload.content,
                        maxHeight: nil
                    )
                    .padding(AgentFlowSpace.u4)
                }
                .screenBackground(sheetPalette)
                .navigationTitle(payload.title)
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("닫기") { previewingContent = nil }
                    }
                }
            }
        }
    }

    private var badgeLabel: String {
        switch request.type {
        case .send: return "발송 별도 승인"
        case .sendCheck: return "발송 확인"
        case .question: return "질문"
        case .result: return "결과 확인"
        case .unknown: return "확인 필요"
        }
    }

    private func effectiveSelectedOption(_ options: [PmWorkTaskChoiceOption]) -> PmWorkTaskChoiceOption? {
        if !selectedOptionId.isEmpty,
           let matched = options.first(where: { $0.id == selectedOptionId }) {
            return matched
        }
        return options.first
    }
}

struct PmWorkTaskPastAttemptsSection: View {
    @Environment(\.colorScheme) private var colorScheme
    let taskId: String
    let attempts: [PmWorkTaskAttempt]
    let onOpenAttempt: (String) -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            Text("지난 시도")
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg2)
            ForEach(Array(attempts.enumerated()), id: \.offset) { _, attempt in
                HStack(spacing: AgentFlowSpace.u2) {
                    Text("\(attempt.attempt)번째 · \(attempt.status.labelKo)")
                        .font(AgentFlowFont.xxs.monospacedDigit())
                        .foregroundStyle(palette.fg3)
                    Spacer(minLength: 0)
                    if let sid = attempt.sessionId, !sid.isEmpty {
                        Button("대화 보기") {
                            onOpenAttempt(sid)
                        }
                        .font(AgentFlowFont.xxs.weight(.medium))
                        .foregroundStyle(palette.fg)
                        .buttonStyle(.plain)
                    }
                }
            }
        }
        .padding(AgentFlowSpace.u2_5)
        .background(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .fill(palette.s1)
        )
        .accessibilityIdentifier("pm-work-task-attempts-\(taskId)")
    }
}

struct PmWorkTaskDetailSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let task: PmWorkTask
    let detail: PmWorkTaskDetail?
    let isLoading: Bool
    let errorMessage: String?
    let canMutate: Bool
    let isBusy: Bool
    let onPause: () -> Void
    let onResume: () -> Void
    let onOpenSession: (String, String) -> Void
    let onClose: () -> Void
    var onRetry: (() -> Void)? = nil

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    HStack {
                        Text(task.statusLabelKo)
                            .font(AgentFlowFont.xxs.weight(.medium))
                            .foregroundStyle(palette.fg2)
                        if let provider = task.provider, !provider.isEmpty {
                            Text("· \(provider)")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                        }
                        Spacer(minLength: 0)
                    }

                    if !task.waitingFor.isEmpty {
                        Text("기다리는 작업: \(task.waitingFor.map(\.title).joined(separator: ", "))")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                    }

                    if let changed = task.changedFiles {
                        Text("바뀐 파일 \(changed)개")
                            .font(AgentFlowFont.xxs.monospacedDigit())
                            .foregroundStyle(palette.fg3)
                    }

                    if let errorMessage {
                        NaraNote(
                            message: errorMessage,
                            tone: .failed,
                            actionTitle: onRetry != nil ? NaraCopy.retryAction : nil,
                            actionIdentifier: "pm-work-tasks-detail-retry",
                            onAction: onRetry
                        )
                    }

                    if isLoading && detail == nil {
                        ProgressView()
                    }

                    if let activity = task.activity, !activity.isEmpty {
                        Text(activity)
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg)
                    }

                    if let result = detail?.result {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                            Text(result.choice.map { "고른 항목: \($0.title)" } ?? result.title)
                                .font(AgentFlowFont.ui.weight(.semibold))
                                .foregroundStyle(palette.fg)
                            switch result.content {
                            case .choice(_, let options):
                                if let chosen = options.first(where: { $0.id == result.choice?.id }) ?? options.first {
                                    PmWorkTaskContentPreview(
                                        format: chosen.format,
                                        content: chosen.content,
                                        maxHeight: 220
                                    )
                                }
                            case .approval(_, let format, let content):
                                PmWorkTaskContentPreview(
                                    format: format,
                                    content: content,
                                    maxHeight: 220
                                )
                            default:
                                EmptyView()
                            }
                        }
                    }

                    if let detail, detail.hasAttemptsField, !detail.attempts.isEmpty {
                        PmWorkTaskPastAttemptsSection(
                            taskId: task.id,
                            attempts: detail.attempts,
                            onOpenAttempt: { sid in
                                onOpenSession(sid, "\(task.title) · 지난 시도")
                            }
                        )
                    }

                    if task.canPause || task.canResume {
                        HStack(spacing: AgentFlowSpace.u2) {
                            if task.canPause {
                                Button(isBusy ? "처리 중..." : "멈추기", action: onPause)
                                    .buttonStyle(SurfaceSecondaryButtonStyle())
                                    .disabled(!canMutate || isBusy)
                            }
                            if task.canResume {
                                Button(isBusy ? "처리 중..." : "이어 가기", action: onResume)
                                    .buttonStyle(AchromaticPrimaryButtonStyle())
                                    .disabled(!canMutate || isBusy)
                            }
                        }
                    }
                }
                .padding(AgentFlowSpace.u4)
            }
            .screenBackground(palette)
            .navigationTitle(task.title)
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기", action: onClose)
                }
            }
        }
    }
}
