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
    var canContinueTeam: Bool = false
    var continueTeamDisabledReason: String? = nil
    var onContinueTeam: (() -> Void)? = nil
    var canMutateTasks: Bool = false
    var taskActionDisabledReason: String? = nil
    var onResumeTask: ((PmWorkTask) -> Void)? = nil
    var onUnblock: ((PmWorkTaskUnblockTarget) -> Void)? = nil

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

            if model.hasPmTeamSummary, let pm = model.view?.pm {
                pmTeamSummaryCard(pm, palette: palette)
                    .padding(.bottom, AgentFlowSpace.u2)
            }

            if !model.tasks.isEmpty {
                PmWorkTaskResultsSummaryCard(
                    tasks: model.tasks,
                    verification: model.taskResultVerification(for:)
                )
                .padding(.bottom, AgentFlowSpace.u2)

                filterBar(palette: palette)
                    .padding(.bottom, AgentFlowSpace.u2)
                    .overlay(alignment: .bottom) {
                        Rectangle()
                            .fill(palette.line)
                            .frame(height: AgentFlowBorder.hairline)
                    }

                taskOutcomeSummaryBar(palette: palette)
                    .padding(.vertical, AgentFlowSpace.u1_5)
            } else if model.hasPmTeamSummary, let pm = model.view?.pm {
                Text(pm.emptyTasksSummaryKo)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.bottom, AgentFlowSpace.u2)
                    .accessibilityIdentifier("pm-work-tasks-empty-team-copy")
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
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: AgentFlowSpace.u1) {
                filterButton(.all, label: "전체 \(model.tasks.count)", palette: palette)
                filterButton(.needsReview, label: "확인 필요 \(model.needsReviewCount)", palette: palette)
                filterButton(.running, label: "진행 중 \(model.runningCount)", palette: palette)
                if model.missingCount > 0 || model.filter == .missing {
                    filterButton(.missing, label: "누락 \(model.missingCount)", palette: palette)
                }
            }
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
        let verification = model.taskResultVerification(for: task)
        let evidence = task.resolveEvidence(verification: verification)
        let scopedSkillEvidence = model.taskSkillEvidence(for: task)
        let meta = metaParts(task)
        let sanitizedTitle = PmWorkTaskTextSanitizer.sanitize(task.title)
        let limitStopped = task.team?.isLimitStopped == true
        let taskBusy = model.busyTaskId == task.id
        let continueBlockedReason: String? = limitStopped
            ? (task.continueBlockedReasonKo ?? (canMutateTasks ? nil : taskActionDisabledReason))
            : nil
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            Button {
                onSelectTask(task)
            } label: {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                        Text(sanitizedTitle)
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
                    HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u1_5) {
                        Text("결과 \(evidence.bucket.labelKo)")
                            .font(AgentFlowFont.xxxs.weight(.medium))
                            .foregroundStyle(statusColor(evidence.bucket.tone, palette: palette))
                            .fixedSize()
                            .accessibilityIdentifier("pm-result-outcome-\(task.id)")
                        if !meta.isEmpty {
                            Text(meta)
                                .font(AgentFlowFont.xxs.monospacedDigit())
                                .foregroundStyle(palette.fg3)
                                .lineLimit(2)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                    if scopedSkillEvidence != nil {
                        PmWorkTaskSkillEvidenceSection(
                            evidence: scopedSkillEvidence,
                            isChecks: task.completion == .checks,
                            connectionStale: model.connectionStale || model.detailRefreshPendingAfterReconnect,
                            readError: model.loadError != nil,
                            compact: true,
                            identifier: "pm-work-task-skill-row-\(task.id)"
                        )
                    }
                }
                .frame(maxWidth: .infinity, minHeight: isCompactTouch ? 44 : 0, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if limitStopped {
                HStack(spacing: AgentFlowSpace.u2) {
                    Button(taskBusy ? "이어 하는 중..." : "이어 하기") {
                        onResumeTask?(task)
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
                    .disabled(!canMutateTasks || !task.canResume || taskBusy || onResumeTask == nil)
                    .accessibilityIdentifier("pm-work-task-continue-\(task.id)")

                    if let continueBlockedReason, !continueBlockedReason.isEmpty {
                        Text(continueBlockedReason)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityIdentifier("pm-work-task-continue-reason-\(task.id)")
                    }
                }
            }
            if let unblock = task.unblock, let buttonLabel = unblock.buttonLabelKo, let onUnblock {
                Button(buttonLabel) {
                    onUnblock(unblock)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                .accessibilityIdentifier("pm-unblock-\(unblock.rawValue)")
            }
        }
        .padding(.horizontal, AgentFlowSpace.u1_5)
        .padding(.vertical, isCompactTouch ? AgentFlowSpace.u3 : AgentFlowSpace.u2_5)
        .background(isActive ? palette.sel : Color.clear)
        .accessibilityIdentifier("pm-work-task-row-\(task.id)")
    }

    private func taskOutcomeSummaryBar(palette: AgentFlowPalette) -> some View {
        let parts = [
            "완료 \(model.doneCount)",
            "실패 \(model.failedCount)",
            "보류 \(model.pausedCount)",
            "누락 \(model.missingCount)"
        ]
        return Text(parts.joined(separator: " · "))
            .font(AgentFlowFont.xxxs.monospacedDigit())
            .foregroundStyle(palette.fg3)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier("pm-work-tasks-outcome-summary")
    }

    @ViewBuilder
    private func pmTeamSummaryCard(_ pm: PmWorkTaskPmSummary, palette: AgentFlowPalette) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        let stateLabel = pm.team?.effectiveStateLabelKo(children: pm.children) ?? "팀 상태"
        let stateTone = pm.team?.effectiveStateTone(children: pm.children) ?? .needs
        let limitStopped = pm.team?.isLimitStopped == true
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(stateLabel)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(statusColor(stateTone, palette: palette))
                    .accessibilityIdentifier("pm-team-summary-state")
                Spacer(minLength: 0)
                if let reason = pm.team?.stopReason?.labelKo {
                    Text(reason)
                        .font(AgentFlowFont.xxxs.weight(.medium))
                        .foregroundStyle(palette.fg3)
                }
            }
            if pm.isChildrenUnobserved {
                Text("팀원: 확인할 수 없음")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("pm-team-children-unobserved")
            } else if let summary = pm.children?.summaryLabelKo {
                Text("팀원 · \(summary)")
                    .font(AgentFlowFont.xxs.monospacedDigit())
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("pm-team-children-summary")
            }
            if let team = pm.team {
                Text(team.usageLabelKo)
                    .font(AgentFlowFont.xxxs.monospacedDigit())
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("pm-team-usage-summary")
                if limitStopped {
                    Text(team.stopReason == .timeout
                        ? "실행 시간 상한에 도달했어요. 이어 하기로 계속할 수 있어요."
                        : "사용량 상한에 도달했어요. 이어 하기로 계속할 수 있어요.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.amb)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("pm-team-budget-notice")
                    if let onContinueTeam {
                        Button(model.isContinuingPmTeam ? "이어 하는 중..." : "이어 하기", action: onContinueTeam)
                            .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
                            .disabled(!canContinueTeam || model.isContinuingPmTeam)
                            .accessibilityIdentifier("pm-team-continue-btn")
                        if !canContinueTeam, let continueTeamDisabledReason, !continueTeamDisabledReason.isEmpty {
                            Text(continueTeamDisabledReason)
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg3)
                                .fixedSize(horizontal: false, vertical: true)
                                .accessibilityIdentifier("pm-team-continue-reason")
                        }
                    }
                }
            }
            if let continueError = model.pmTeamContinueError, !continueError.isEmpty {
                Text(continueError)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.failed)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("pm-team-continue-error")
            }
        }
        .padding(AgentFlowSpace.u2_5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .accessibilityIdentifier("pm-team-summary-card")
    }

    private func metaParts(_ task: PmWorkTask) -> String {
        var parts: [String] = []
        if let provider = task.provider, !provider.isEmpty {
            parts.append(provider)
        }
        if let completionLabel = task.completionLabelKo {
            parts.append(completionLabel)
        }
        if task.isTodoUnobserved {
            parts.append("할 일 확인할 수 없음")
        } else if let todo = task.todo {
            parts.append("할 일 \(todo.done)/\(todo.total)")
        }
        if task.isChildrenUnobserved {
            parts.append("팀원 확인할 수 없음")
        } else if let summary = task.children?.summaryLabelKo {
            parts.append("팀원 \(summary)")
        }
        if let team = task.team {
            parts.append(team.effectiveStateLabelKo(children: task.children))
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

struct PmWorkTaskResultsSummaryCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let tasks: [PmWorkTask]
    let verification: (PmWorkTask) -> PmWorkTaskResultVerification

    var body: some View {
        let plans = PmWorkTasksResultPlanner.splitApprovedPlans(tasks)
        if !plans.current.isEmpty {
            let palette = AgentFlowPalette.resolved(for: colorScheme)
            let counts = PmWorkTasksResultPlanner.summarize(plans.current, verification: verification)
            let earlierCounts = PmWorkTasksResultPlanner.summarize(plans.earlier, verification: verification)
            let gateLabel = plans.earlier.isEmpty ? "전체 완료" : "최근 계획 완료"
            let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                HStack(spacing: AgentFlowSpace.u2) {
                    Text("결과 요약")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Spacer(minLength: 0)
                    if counts.allComplete {
                        StatusPill(text: gateLabel, tone: .done)
                            .accessibilityIdentifier("pm-results-all-complete")
                    }
                }
                Text("완료 \(counts.succeeded) · 실패 \(counts.failed) · 보류 \(counts.deferred) · 누락 \(counts.missing)")
                    .font(AgentFlowFont.xxxs.monospacedDigit())
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("pm-results-current-summary")
                if earlierCounts.total > 0 {
                    Text("이전 계획 · 완료 \(earlierCounts.succeeded) · 실패 \(earlierCounts.failed) · 보류 \(earlierCounts.deferred) · 누락 \(earlierCounts.missing)")
                        .font(AgentFlowFont.xxxs.monospacedDigit())
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(AgentFlowSpace.u2_5)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(shape.fill(palette.s1))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            .accessibilityIdentifier("pm-results-summary-card")
        }
    }
}

struct PmWorkTasksMobileTriggerBar: View {
    @Environment(\.colorScheme) private var colorScheme
    let count: Int
    var pmSummary: PmWorkTaskPmSummary? = nil
    let action: () -> Void

    private var labelText: String {
        if count == 0, let pmSummary, pmSummary.hasTeamInfo {
            return pmSummary.team?.effectiveStateLabelKo(children: pmSummary.children) ?? "팀 상태"
        }
        return "작업 \(count)"
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack {
            Spacer(minLength: 0)
            Button(action: action) {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Text(labelText)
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
    var continueDisabledReason: String? = nil
    let onBackToPm: () -> Void
    let onPause: () -> Void
    let onResume: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let limitStopped = task?.team?.isLimitStopped == true
        let barBlockedReason: String? = {
            guard limitStopped, let task else { return nil }
            return task.continueBlockedReasonKo ?? (canMutate ? nil : continueDisabledReason)
        }()
        VStack(alignment: .leading, spacing: 0) {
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

                if let task, limitStopped {
                    Button(isBusy ? "이어 하는 중..." : "이어 하기", action: onResume)
                        .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
                        .disabled(!canMutate || isBusy || !task.canResume)
                        .accessibilityIdentifier("pm-task-continue-\(task.id)")
                } else if let task, task.canPause || task.canResume {
                    Menu {
                        if task.canPause {
                            Button("멈추기", action: onPause)
                                .disabled(!canMutate || isBusy)
                        }
                        if task.canResume {
                            Button("이어 하기", action: onResume)
                                .disabled(!canMutate || isBusy)
                        }
                    } label: {
                        Image(systemName: "ellipsis")
                            .foregroundStyle(palette.fg2)
                            .frame(minWidth: AgentFlowComponentSize.controlMd, minHeight: AgentFlowComponentSize.controlMd)
                            .contentShape(Rectangle())
                    }
                    .disabled(!canMutate || isBusy)
                    .accessibilityLabel("작업 관리")
                    .accessibilityIdentifier("pm-task-more-\(task.id)")
                }
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u1_5)

            if let barBlockedReason, !barBlockedReason.isEmpty {
                Text(barBlockedReason)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .padding(.bottom, AgentFlowSpace.u1_5)
                    .accessibilityIdentifier("work-task-session-continue-reason")
            }
        }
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
                Text(PmWorkTaskTextSanitizer.sanitize(request.title))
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
                    Text(PmWorkTaskTextSanitizer.sanitize(summary))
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
                                Text(PmWorkTaskTextSanitizer.sanitize(option.title))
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
                                title: PmWorkTaskTextSanitizer.sanitize(selectedOption.title),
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
                    Text(PmWorkTaskTextSanitizer.sanitize(summary))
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
                            title: PmWorkTaskTextSanitizer.sanitize(request.title),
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
                    Text(PmWorkTaskTextSanitizer.sanitize(context))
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
                                    Text(PmWorkTaskTextSanitizer.sanitize(option.title))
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

struct PmWorkTaskSkillEvidenceSection: View {
    @Environment(\.colorScheme) private var colorScheme
    let evidence: PmWorkTaskSkillEvidence?
    let isChecks: Bool
    let connectionStale: Bool
    let readError: Bool
    let compact: Bool
    let identifier: String

    private func toneColor(_ tone: StatusTone, palette: AgentFlowPalette) -> Color {
        switch tone {
        case .needs: return palette.amb
        case .done: return palette.done
        case .failed: return palette.failed
        default: return palette.fg3
        }
    }

    private var validEvidence: PmWorkTaskSkillEvidence? {
        guard let evidence, !evidence.isContradictory else { return nil }
        return evidence
    }

    private var summary: (label: String, tone: StatusTone, note: String, counts: String?) {
        if let evidence = validEvidence {
            let label: String
            let tone: StatusTone
            let note: String
            switch evidence.status {
            case .delivered:
                label = "전달 확인"
                tone = .done
                note = "작업자에게 본문을 보냈어요."
            case .listed:
                label = "목록만 제공"
                tone = .needs
                note = "스킬 목록을 보냈어요."
            case .failed:
                label = "전달 실패"
                tone = .failed
                note = "요청이 거절되었거나 전달 중 오류가 발생했어요."
            case .unobservable:
                label = "미확인"
                tone = .idle
                note = evidence.revokedWithPendingReads
                    ? "전달을 확인하기 전에 연결이 끝났어요."
                    : PmWorkTaskSkillEvidence.unobservableNoteKo(evidence.reason)
            }
            var parts: [String] = []
            if evidence.counts.listAllowedCount > 0 { parts.append("목록 \(evidence.counts.listAllowedCount)") }
            if evidence.counts.bodyDeliveredAllowedCount > 0 { parts.append("본문 \(evidence.counts.bodyDeliveredAllowedCount)") }
            if evidence.counts.refDeliveredAllowedCount > 0 { parts.append("참고 \(evidence.counts.refDeliveredAllowedCount)") }
            if evidence.counts.failureCount > 0 { parts.append("거절·미일치 \(evidence.counts.failureCount)") }
            if evidence.counts.pendingReadCount > 0 { parts.append("대기 \(evidence.counts.pendingReadCount)") }
            if evidence.eventsTruncated { parts.append("기록 일부 생략") }
            return (label, tone, note, parts.isEmpty ? nil : parts.joined(separator: " · "))
        }
        let note: String
        if readError {
            note = "최신 기록을 불러오지 못했어요."
        } else if connectionStale {
            note = "최신 기록을 확인하고 있어요."
        } else if isChecks {
            note = "코드 작업은 실행 기록에서 확인하세요."
        } else {
            note = "이 시도의 전달 기록이 없어요."
        }
        return ("미확인", .idle, note, nil)
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let resolved = summary

        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u1_5) {
                Text("스킬 근거")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                Text(resolved.label)
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(toneColor(resolved.tone, palette: palette))
                if validEvidence?.isSelectiveUnsupported == true {
                    Text("선택형 미지원")
                        .font(AgentFlowFont.xxxs.weight(.medium))
                        .foregroundStyle(palette.fg2)
                        .accessibilityIdentifier("pm-skill-selective-unsupported")
                }
                Spacer(minLength: 0)
                Text("읽음 미확인")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .accessibilityIdentifier("pm-skill-read-unconfirmed")
            }
            if !compact {
                Text(resolved.note)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let countsText = resolved.counts {
                Text(countsText)
                    .font(AgentFlowFont.xxxs.monospacedDigit())
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !compact, let evidence = validEvidence, !evidence.skills.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    ForEach(evidence.skills) { skill in
                        let bodyDelivered = skill.bodyStatus == .delivered
                        let refDelivered = skill.referenceStatus == .delivered
                        let sentInline = skill.deliveryChannel == .inlineBody && skill.bodyDeliveredToWorker
                        let meta: String = {
                            var items: [String] = [skill.missing ? "누락" : skill.status.labelKo]
                            if let channel = skill.deliveryChannel {
                                items.append(channel.labelKo)
                            }
                            if sentInline { items.append("본문 직접 전달") }
                            if bodyDelivered || sentInline {
                                if let source = skill.source, !source.isEmpty {
                                    items.append(PmWorkTaskSkillEvidence.sourceLabelKo(source))
                                }
                                if let version = skill.version, !version.isEmpty {
                                    items.append(version)
                                }
                            }
                            if bodyDelivered {
                                if let approvalVersion = skill.approvalVersion {
                                    items.append("승인 v\(approvalVersion)")
                                }
                                if let bytes = skill.bodyBytes {
                                    items.append("\(bytes.formatted()) B")
                                }
                            }
                            if refDelivered, let refBytes = skill.referenceBytes {
                                items.append("참고 \(refBytes.formatted()) B")
                            }
                            if skill.truncated { items.append("일부 생략") }
                            if (skill.missing || skill.status == .failed), let reason = skill.reason, !reason.isEmpty {
                                items.append("사유 \(reason)")
                            }
                            return items.joined(separator: " · ")
                        }()
                        HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u1_5) {
                            Text(skill.skillId)
                                .font(AgentFlowFont.xxxs.weight(.semibold))
                                .foregroundStyle(palette.fg)
                            Text(meta)
                                .font(AgentFlowFont.xxxs.monospacedDigit())
                                .foregroundStyle(palette.fg2)
                                .fixedSize(horizontal: false, vertical: true)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .padding(.horizontal, AgentFlowSpace.u2)
                        .padding(.vertical, AgentFlowSpace.u1)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                .fill(palette.s2)
                        )
                    }
                }
            }
        }
        .padding(compact ? 0 : AgentFlowSpace.u2_5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            compact
                ? nil
                : RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .fill(palette.s1)
        )
        .accessibilityIdentifier(identifier)
    }
}

struct PmWorkTaskPastAttemptsSection: View {
    @Environment(\.colorScheme) private var colorScheme
    let taskId: String
    let completion: PmWorkTaskCompletion?
    let scopeMatches: Bool
    let connectionStale: Bool
    let readError: Bool
    let attempts: [PmWorkTaskAttempt]
    let onOpenAttempt: (String) -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            Text("지난 시도")
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg2)
            ForEach(Array(attempts.enumerated()), id: \.offset) { _, attempt in
                let scopedEvidence = PmWorkTaskSkillEvidence.scoped(
                    attempt.skillEvidence,
                    expectedAttempt: attempt.attempt,
                    expectedSessionId: attempt.sessionId,
                    completion: completion,
                    scopeMatches: scopeMatches,
                    connectionStale: connectionStale || readError
                )
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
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
                    if completion != .checks {
                        PmWorkTaskSkillEvidenceSection(
                            evidence: scopedEvidence,
                            isChecks: false,
                            connectionStale: connectionStale,
                            readError: readError,
                            compact: true,
                            identifier: "pm-work-task-attempt-skill-\(taskId)-\(attempt.attempt)"
                        )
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
    let detailError: String?
    var actionError: String? = nil
    let canMutate: Bool
    let isBusy: Bool
    var connectionStale: Bool = false
    var onUnblock: ((PmWorkTaskUnblockTarget) -> Void)? = nil
    let onPause: () -> Void
    let onResume: () -> Void
    let onOpenSession: (String, String) -> Void
    let onClose: () -> Void
    var onRetry: (() -> Void)? = nil

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let sanitizedTaskTitle = PmWorkTaskTextSanitizer.sanitize(task.title)
        let verification: PmWorkTaskResultVerification = {
            if !task.requiresDetailResultVerification {
                return .present
            }
            if detailError != nil {
                return .failed
            }
            if connectionStale || detail == nil {
                return .pending
            }
            return PmWorkTaskResultVerification.resolve(task: task, detail: detail)
        }()
        let evidence = task.resolveEvidence(verification: verification)
        let limitStopped = task.team?.isLimitStopped == true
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
                        if let completionLabel = task.completionLabelKo {
                            Text("· \(completionLabel)")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                        }
                        Spacer(minLength: 0)
                        StatusPill(text: evidence.outcomeLabelKo, tone: evidence.bucket.tone)
                            .accessibilityIdentifier("pm-work-task-detail-outcome-\(task.id)")
                    }

                    if evidence.bucket == .missing || verification == .pending || verification == .failed {
                        NaraNote(
                            message: evidence.outcomeLabelKo,
                            reason: evidence.nextActionKo,
                            tone: verification == .failed ? .failed : .warning
                        )
                        .accessibilityIdentifier("pm-work-task-detail-verification-\(task.id)")
                    }

                    if !task.waitingFor.isEmpty {
                        let waitingTitles = task.waitingFor
                            .map { PmWorkTaskTextSanitizer.sanitize($0.title) }
                            .joined(separator: ", ")
                        Text("기다리는 작업: \(waitingTitles)")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                            .fixedSize(horizontal: false, vertical: true)
                    }

                    if task.isChangedFilesUnobserved {
                        Text("바뀐 파일: 확인할 수 없음")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    } else if let changed = task.changedFiles {
                        Text("바뀐 파일 \(changed)개")
                            .font(AgentFlowFont.xxs.monospacedDigit())
                            .foregroundStyle(palette.fg3)
                    }

                    if let unblock = task.unblock, let unblockGuidance = unblock.guidanceKo {
                        NaraNote(
                            message: unblockGuidance,
                            tone: .warning,
                            actionTitle: onUnblock != nil ? unblock.buttonLabelKo : nil,
                            actionIdentifier: "pm-work-task-unblock-action-\(unblock.rawValue)",
                            onAction: onUnblock.map { handler in { handler(unblock) } }
                        )
                        .accessibilityIdentifier("pm-work-task-unblock-\(task.id)")
                    }

                    if task.team != nil || task.isChildrenUnobserved || (task.children?.total ?? 0) > 0 {
                        taskTeamDetailCard(palette: palette)
                    }

                    if let detail, !detail.childItems.isEmpty {
                        taskChildItemsSection(detail.childItems, palette: palette)
                    }

                    let scopedSkillEvidence = PmWorkTaskSkillEvidence.scoped(
                        detail?.task.skillEvidence ?? task.skillEvidence,
                        expectedAttempt: task.attempt ?? 1,
                        expectedSessionId: task.sessionId,
                        completion: task.completion,
                        scopeMatches: detail == nil || detail?.task.scopeKey == task.scopeKey,
                        connectionStale: connectionStale || detailError != nil
                    )
                    PmWorkTaskSkillEvidenceSection(
                        evidence: scopedSkillEvidence,
                        isChecks: task.completion == .checks,
                        connectionStale: connectionStale || (isLoading && detail == nil),
                        readError: detailError != nil,
                        compact: false,
                        identifier: "pm-work-task-skill-evidence-\(task.id)"
                    )

                    if let detailError {
                        NaraNote(
                            message: detailError,
                            tone: .failed,
                            actionTitle: onRetry != nil ? NaraCopy.retryAction : nil,
                            actionIdentifier: "pm-work-tasks-detail-retry",
                            onAction: onRetry
                        )
                    }

                    if let actionError {
                        NaraNote(
                            message: actionError,
                            tone: .failed
                        )
                        .accessibilityIdentifier("pm-work-tasks-detail-action-error")
                    }

                    if isLoading && detail == nil {
                        ProgressView()
                    }

                    if let activity = task.activity, !activity.isEmpty {
                        Text(PmWorkTaskTextSanitizer.sanitize(activity))
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)
                    }

                    if let result = detail?.result {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                            let resultTitle = result.choice
                                .map { "고른 항목: \(PmWorkTaskTextSanitizer.sanitize($0.title))" }
                                ?? PmWorkTaskTextSanitizer.sanitize(result.title)
                            Text(resultTitle)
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
                            completion: task.completion,
                            scopeMatches: detail.task.scopeKey == task.scopeKey,
                            connectionStale: connectionStale || detailError != nil,
                            readError: detailError != nil,
                            attempts: detail.attempts,
                            onOpenAttempt: { sid in
                                onOpenSession(sid, "\(sanitizedTaskTitle) · 지난 시도")
                            }
                        )
                    }

                    if limitStopped || task.canPause || task.canResume {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                            HStack(spacing: AgentFlowSpace.u2) {
                                if task.canPause && !limitStopped {
                                    Button(isBusy ? "처리 중..." : "멈추기", action: onPause)
                                        .buttonStyle(SurfaceSecondaryButtonStyle())
                                        .disabled(!canMutate || isBusy)
                                }
                                if limitStopped || task.canResume {
                                    Button(isBusy ? "이어 하는 중..." : "이어 하기", action: onResume)
                                        .buttonStyle(AchromaticPrimaryButtonStyle())
                                        .disabled(!canMutate || isBusy || !task.canResume)
                                        .accessibilityIdentifier("pm-work-task-detail-continue-\(task.id)")
                                }
                            }
                            if limitStopped, let reason = task.continueBlockedReasonKo {
                                Text(reason)
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg3)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                }
                .padding(AgentFlowSpace.u4)
            }
            .screenBackground(palette)
            .navigationTitle(sanitizedTaskTitle)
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

    @ViewBuilder
    private func taskTeamDetailCard(palette: AgentFlowPalette) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        let stateLabel = task.team?.effectiveStateLabelKo(children: task.children) ?? "팀 상태"
        let limitStopped = task.team?.isLimitStopped == true
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(stateLabel)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: 0)
                if let reason = task.team?.stopReason?.labelKo {
                    Text(reason)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                }
            }
            if task.isChildrenUnobserved {
                Text("팀원: 확인할 수 없음")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            } else if let summary = task.children?.summaryLabelKo {
                Text("팀원 · \(summary)")
                    .font(AgentFlowFont.xxs.monospacedDigit())
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let team = task.team {
                Text(team.usageLabelKo)
                    .font(AgentFlowFont.xxxs.monospacedDigit())
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                if limitStopped {
                    Text(team.stopReason == .timeout
                        ? "실행 시간 상한에 도달했어요. 이어 하기로 계속할 수 있어요."
                        : "사용량 상한에 도달했어요. 이어 하기로 계속할 수 있어요.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.amb)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .padding(AgentFlowSpace.u2_5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .accessibilityIdentifier("pm-work-task-team-\(task.id)")
    }

    private func taskChildItemsSection(_ items: [PmWorkTaskChildItem], palette: AgentFlowPalette) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        let parentTeamActive = task.team.map { $0.state == .running || $0.state == .stopping } ?? (task.status == .running)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            Text("팀원 활동 (\(items.count))")
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg2)
            ForEach(items) { item in
                let isUnconfirmed = item.isEffectivelyUnconfirmed(parentTeamActive: parentTeamActive)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                        Text(PmWorkTaskTextSanitizer.sanitize(item.title))
                            .font(AgentFlowFont.xxs.weight(.medium))
                            .foregroundStyle(palette.fg)
                            .lineLimit(1)
                        Spacer(minLength: 0)
                        Text(item.effectiveStatusLabelKo(parentTeamActive: parentTeamActive))
                            .font(AgentFlowFont.xxxs.weight(.medium))
                            .foregroundStyle(isUnconfirmed ? palette.amb : palette.fg3)
                            .accessibilityIdentifier("pm-task-child-status-\(item.id)")
                    }
                    let meta = [
                        item.role,
                        item.model.map(PmWorkTaskTextSanitizer.sanitize),
                        item.totalTokens.map { "\($0.formatted()) 토큰" }
                    ]
                        .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                        .filter { !$0.isEmpty }
                    if !meta.isEmpty {
                        Text(meta.joined(separator: " · "))
                            .font(AgentFlowFont.xxxs.monospacedDigit())
                            .foregroundStyle(palette.fg3)
                    }
                    if let summary = item.summary, !summary.isEmpty {
                        Text(PmWorkTaskTextSanitizer.sanitize(summary))
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(AgentFlowSpace.u2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(shape.fill(palette.s1))
                .accessibilityIdentifier("pm-work-task-child-\(item.id)")
            }
        }
        .accessibilityIdentifier("pm-work-task-children-\(task.id)")
    }
}
