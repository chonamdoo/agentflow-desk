import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct SwarmPlanSection: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    private let projectId: String
    private let authContextKey: String?
    private let canMutate: Bool
    private let isSessionArchived: Bool
    private let blockedReason: String?
    private let refreshTrigger: UInt64
    private let repository: (any SwarmBatchRepository)?
    private let workTasksModel: PmWorkTasksViewModel?
    private let isWorkTasksExpected: Bool
    private let onRefreshWorkTasks: (() -> Void)?
    private let onResumeWorkTask: ((PmWorkTask) -> Void)?
    private let onMutated: (() -> Void)?
    private let onUnblock: ((PmWorkTaskUnblockTarget) -> Void)?
    private let onProposedChange: ((Bool) -> Void)?
    @State private var viewModel: SwarmPlanViewModel
    @State private var expandedBatchIds: Set<String> = []
    @State private var pendingRejectBatch: SwarmPlanBatch?
    @State private var editingBatch: SwarmPlanBatch?
    @State private var editingSlices: [SwarmPlanSliceEdit] = []
    @State private var activeEditSheetId: String?

    static func rejectAlertModel() -> NaraAlertModel {
        NaraAlertModel(
            id: Self.rejectAlertId,
            title: "병렬 계획을 거절할까요?",
            message: "이 계획은 실행되지 않아요. 필요하면 PM에게 새 계획을 요청할 수 있어요.",
            primaryLabel: "거절",
            secondaryLabel: "닫기"
        )
    }

    private static let rejectAlertId = "swarm-plan-reject-confirm"
    private static let editSheetId = "swarm-plan-edit-sheet"

    public init(
        projectId: String,
        authContextKey: String? = nil,
        canMutate: Bool,
        isSessionArchived: Bool = false,
        blockedReason: String? = nil,
        refreshTrigger: UInt64 = 0,
        repository: (any SwarmBatchRepository)?,
        viewModel: SwarmPlanViewModel = SwarmPlanViewModel(),
        workTasksModel: PmWorkTasksViewModel? = nil,
        isWorkTasksExpected: Bool = false,
        onRefreshWorkTasks: (() -> Void)? = nil,
        onResumeWorkTask: ((PmWorkTask) -> Void)? = nil,
        onMutated: (() -> Void)? = nil,
        onUnblock: ((PmWorkTaskUnblockTarget) -> Void)? = nil,
        onProposedChange: ((Bool) -> Void)? = nil
    ) {
        self.projectId = projectId
        self.authContextKey = authContextKey
        self.canMutate = canMutate
        self.isSessionArchived = isSessionArchived
        self.blockedReason = blockedReason
        self.refreshTrigger = refreshTrigger
        self.repository = repository
        self._viewModel = State(initialValue: viewModel)
        self.workTasksModel = workTasksModel
        self.isWorkTasksExpected = isWorkTasksExpected
        self.onRefreshWorkTasks = onRefreshWorkTasks
        self.onResumeWorkTask = onResumeWorkTask
        self.onMutated = onMutated
        self.onUnblock = onUnblock
        self.onProposedChange = onProposedChange
    }

    private var effectiveCanMutate: Bool {
        canMutate && !isSessionArchived
    }

    private var workTasksLoadFailed: Bool {
        guard isWorkTasksExpected,
              let workTasksModel,
              !workTasksModel.isFeatureDisabled else {
            return false
        }
        return workTasksModel.loadError != nil
            || workTasksModel.isScopeDenied
            || workTasksModel.isMismatchedOwner
    }

    private var workTasksPending: Bool {
        guard isWorkTasksExpected,
              let workTasksModel,
              !workTasksLoadFailed,
              !workTasksModel.isFeatureDisabled else {
            return false
        }
        return workTasksModel.isLoading || (!workTasksModel.hasResolvedInitialLoad && workTasksModel.view == nil)
    }

    private var workTasksBusy: Bool {
        guard let workTasksModel else { return false }
        return workTasksModel.busyTaskId != nil || workTasksModel.busyRequestId != nil
    }

    private var workTasksLocked: Bool {
        workTasksPending || workTasksLoadFailed || workTasksBusy
    }

    private var canMutatePlan: Bool {
        effectiveCanMutate && !workTasksLocked && !viewModel.isLoading && viewModel.loadError == nil
    }

    private var sharedTasks: [PmWorkTask]? {
        guard let workTasksModel, !workTasksModel.isFeatureDisabled, !workTasksModel.isMismatchedOwner, !workTasksModel.isScopeDenied else {
            return nil
        }
        return workTasksModel.view?.tasks
    }

    private var loadTaskKey: String {
        "\(projectId)|\(authContextKey ?? "offline")|\(refreshTrigger)"
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if !viewModel.batches.isEmpty || viewModel.loadError != nil || workTasksLoadFailed {
                HStack(spacing: AgentFlowSpace.u2) {
                    Text("병렬 작업 계획")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg2)
                    Spacer(minLength: 0)
                    Button("새로고침") {
                        Task {
                            await viewModel.load(
                                projectId: projectId,
                                authContextKey: authContextKey,
                                repository: repository
                            )
                        }
                        onRefreshWorkTasks?()
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                    .disabled(viewModel.isLoading || (workTasksModel?.isLoading == true))
                    .accessibilityIdentifier("swarm-plan-refresh")
                }
            }

            if let loadError = viewModel.loadError {
                NaraNote(
                    message: "병렬 계획을 불러오지 못했어요",
                    reason: loadError,
                    tone: .failed,
                    actionTitle: NaraCopy.retryAction,
                    actionIdentifier: "swarm-plan-reload-button",
                    onAction: {
                        Task {
                            await viewModel.load(
                                projectId: projectId,
                                authContextKey: authContextKey,
                                repository: repository
                            )
                        }
                        onRefreshWorkTasks?()
                    }
                )
                .accessibilityIdentifier("swarm-plan-load-error")
            }

            if workTasksLoadFailed {
                NaraNote(
                    message: "작업 목록 정본을 불러오지 못했어요",
                    reason: "작업 목록 정본을 불러오지 못해 스웜 실행·재시도를 잠갔어요. 새로고침 후 다시 확인해 주세요.",
                    tone: .failed,
                    actionTitle: onRefreshWorkTasks != nil ? NaraCopy.retryAction : nil,
                    actionIdentifier: "swarm-work-tasks-reload-button",
                    onAction: onRefreshWorkTasks
                )
                .accessibilityIdentifier("swarm-work-tasks-load-error")
            }

            if let actionError = viewModel.actionError {
                NaraNote(message: actionError, tone: .failed)
                    .accessibilityIdentifier("swarm-plan-action-error")
            }

            if let actionNotice = viewModel.actionNotice {
                NaraNote(message: actionNotice, tone: .neutral)
                    .accessibilityIdentifier("swarm-plan-action-notice")
            }

            if let wtError = workTasksModel?.actionError, !wtError.isEmpty {
                NaraNote(message: "작업 재시도 오류", reason: wtError, tone: .failed)
                    .accessibilityIdentifier("swarm-work-task-action-error")
            }

            if let wtNotice = workTasksModel?.actionNotice, !wtNotice.isEmpty {
                NaraNote(message: "작업 상태 안내", reason: wtNotice, tone: .neutral)
                    .accessibilityIdentifier("swarm-work-task-action-notice")
            }

            ForEach(viewModel.batches) { batch in
                batchCard(batch, palette: palette)
            }
        }
        .task(id: loadTaskKey) {
            guard repository != nil else { return }
            await viewModel.load(
                projectId: projectId,
                authContextKey: authContextKey,
                repository: repository
            )
        }
        .onChange(of: viewModel.batches.contains(where: \.isProposed), initial: true) { _, hasProposed in
            onProposedChange?(hasProposed)
        }
        .onDisappear {
            onProposedChange?(false)
        }
        .sheet(isPresented: Binding(
            get: { editingBatch != nil },
            set: { if !$0 { closeEditSheet() } }
        )) {
            if let batch = editingBatch {
                SwarmPlanEditSheet(
                    batch: batch,
                    slices: $editingSlices,
                    isSaving: viewModel.inFlightBatchId == batch.batchId,
                    canMutate: canMutatePlan,
                    errorMessage: viewModel.actionError,
                    onClose: { closeEditSheet() },
                    onSave: {
                        let submitted = editingSlices
                        Task {
                            let ok = await viewModel.revise(
                                batch: batch,
                                edits: submitted,
                                projectId: projectId,
                                authContextKey: authContextKey,
                                repository: repository,
                                canMutate: canMutatePlan,
                                onMutated: onMutated
                            )
                            if ok || SwarmPlanErrorCopy.shouldReloadAfterError(code: viewModel.lastActionErrorCode) {
                                closeEditSheet()
                            }
                        }
                    }
                )
            }
        }
        .naraManagedAlert(
            model: pendingRejectBatch.map { _ in Self.rejectAlertModel() },
            onPrimary: {
                guard let target = pendingRejectBatch else { return }
                pendingRejectBatch = nil
                Task {
                    await viewModel.reject(
                        batch: target,
                        projectId: projectId,
                        authContextKey: authContextKey,
                        repository: repository,
                        canMutate: canMutatePlan,
                        onMutated: onMutated
                    )
                }
            },
            onSecondary: {
                pendingRejectBatch = nil
            }
        )
        .onDisappear {
            pendingRejectBatch = nil
            closeEditSheet()
        }
    }

    nonisolated static func isActionDisabled(
        canMutate: Bool,
        inFlightBatchId: String?,
        workTasksLocked: Bool = false,
        isPlanLoading: Bool = false,
        hasPlanLoadError: Bool = false
    ) -> Bool {
        !canMutate || inFlightBatchId != nil || workTasksLocked || isPlanLoading || hasPlanLoadError
    }

    @ViewBuilder
    private func batchCard(_ batch: SwarmPlanBatch, palette: AgentFlowPalette) -> some View {
        let isThisBatchBusy = viewModel.inFlightBatchId == batch.batchId || workTasksBusy
        let isDisabled = Self.isActionDisabled(
            canMutate: effectiveCanMutate,
            inFlightBatchId: viewModel.inFlightBatchId,
            workTasksLocked: workTasksLocked,
            isPlanLoading: viewModel.isLoading,
            hasPlanLoadError: viewModel.loadError != nil
        )
        let isExpanded = batch.isProposed
            || batch.state == "partial_failure"
            || batch.state == "conflict"
            || expandedBatchIds.contains(batch.batchId)
        let hasWorkTaskResume = onResumeWorkTask != nil && !isSessionArchived
        let bulkRetryRefs = batch.isTerminalOrProposed
            ? []
            : SwarmPlanWorkTaskBridge.effectiveKnownFailedRetryRefs(batch: batch, sharedTasks: sharedTasks)
        let unknownCount = batch.isTerminalOrProposed
            ? 0
            : SwarmPlanWorkTaskBridge.effectiveUnknownCount(batch: batch, sharedTasks: sharedTasks)
        let anySliceCanRetry = !batch.isTerminalOrProposed && batch.slices.contains { slice in
            let matched = SwarmPlanWorkTaskBridge.matchWorkTask(in: sharedTasks, batchId: batch.batchId, slice: slice)
            return SwarmPlanWorkTaskBridge.isSliceRetryAllowed(
                slice: slice,
                matchedTask: matched,
                hasWorkTaskResume: hasWorkTaskResume
            )
        }
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text("병렬 계획")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text("조각 \(batch.slices.count)개 · \(String(batch.planSha.prefix(8)))")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                }
                Spacer(minLength: AgentFlowSpace.u2)
                StatusPill(text: batch.stateLabelKo, tone: batch.statusTone)
            }

            if !effectiveCanMutate && (batch.isProposed || !bulkRetryRefs.isEmpty || anySliceCanRetry) {
                NaraNote(
                    message: "이 상태에서는 계획을 바꿀 수 없어요",
                    reason: blockedReason
                        ?? (isSessionArchived
                            ? "보관된 대화에서는 계획을 변경하거나 재시도할 수 없어요."
                            : "읽기 전용이거나 정지·오프라인 상태예요."),
                    tone: .neutral
                )
                .accessibilityIdentifier("swarm-plan-blocked-note-\(batch.batchId)")
            }

            if batch.isProposed && !batch.warnings.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    ForEach(batch.warnings) { warning in
                        let target = warning.unblock
                        let actionLabel = (target?.isKnown == true && onUnblock != nil) ? target?.buttonLabelKo : nil
                        NaraNote(
                            message: "실행 전 안내",
                            reason: PmWorkTaskTextSanitizer.sanitize(warning.message),
                            tone: .warning,
                            actionTitle: actionLabel,
                            actionIdentifier: target.map { "swarm-warning-unblock-\($0.rawValue)" },
                            onAction: (target != nil && actionLabel != nil) ? { onUnblock?(target!) } : nil
                        )
                        .accessibilityIdentifier("swarm-warning-\(warning.code)")
                    }
                }
            }

            if isExpanded {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2_5) {
                    ForEach(Array(batch.slices.enumerated()), id: \.element.id) { index, slice in
                        if index > 0 {
                            AgentFlowGroupedRowDivider(leadingInset: 0)
                        }
                        let matchedTask = SwarmPlanWorkTaskBridge.matchWorkTask(
                            in: sharedTasks,
                            batchId: batch.batchId,
                            slice: slice
                        )
                        let sliceIsUnknown = !batch.isProposed
                            && SwarmPlanWorkTaskBridge.isEffectiveUnknownSlice(slice: slice, matchedTask: matchedTask)
                        let sliceCanRetry = !batch.isTerminalOrProposed
                            && SwarmPlanWorkTaskBridge.isSliceRetryAllowed(
                                slice: slice,
                                matchedTask: matchedTask,
                                hasWorkTaskResume: hasWorkTaskResume
                            )
                        SwarmPlanSliceRow(
                            slice: slice,
                            matchedTask: matchedTask,
                            isProposed: batch.isProposed,
                            sliceIsUnknown: sliceIsUnknown,
                            canRetrySlice: sliceCanRetry,
                            retryEnabled: !isDisabled,
                            isRetrying: isThisBatchBusy,
                            onRetrySlice: {
                                guard !isDisabled, sliceCanRetry else { return }
                                if let matchedTask, matchedTask.canResume, hasWorkTaskResume {
                                    onResumeWorkTask?(matchedTask)
                                } else {
                                    Task {
                                        await viewModel.retry(
                                            batch: batch,
                                            sliceRefs: [slice.ref],
                                            projectId: projectId,
                                            authContextKey: authContextKey,
                                            repository: repository,
                                            canMutate: canMutatePlan,
                                            sharedTasks: sharedTasks,
                                            onMutated: onMutated
                                        )
                                    }
                                }
                            }
                        )
                    }
                }
                .onChange(of: batch.compositionViewKey, initial: true) { _, _ in
                    viewModel.markCompositionsShown(for: batch)
                }
            } else {
                Button("조각 \(batch.slices.count)개 펼치기") {
                    expandedBatchIds.insert(batch.batchId)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
            }

            if !batch.isProposed && unknownCount > 0 {
                Text("상태를 확인하지 못한 작업 \(unknownCount)건은 일괄 재시도에서 제외됩니다.")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("swarm-batch-unknown-count-\(batch.batchId)")
            }

            if batch.isProposed {
                actionButtonsForProposed(batch: batch, isBusy: isThisBatchBusy, isDisabled: isDisabled)
            } else if !bulkRetryRefs.isEmpty {
                Button(isThisBatchBusy ? "다시 시도 중..." : "실패한 조각 다시 시도 (\(bulkRetryRefs.count))") {
                    guard !isDisabled else { return }
                    Task {
                        await viewModel.retry(
                            batch: batch,
                            sliceRefs: bulkRetryRefs,
                            projectId: projectId,
                            authContextKey: authContextKey,
                            repository: repository,
                            canMutate: canMutatePlan,
                            sharedTasks: sharedTasks,
                            onMutated: onMutated
                        )
                    }
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                .disabled(isDisabled)
                .accessibilityIdentifier("swarm-plan-retry-\(batch.batchId)")
            } else if batch.state == "partial_failure" && !anySliceCanRetry {
                Text("다시 시도할 수 있는 작업이 없어요.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
        }
        .padding(AgentFlowSpace.u3_5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard(cornerRadius: AgentFlowRadius.xl)
        .accessibilityIdentifier("swarm-plan-card-\(batch.batchId)")
    }

    @ViewBuilder
    private func actionButtonsForProposed(batch: SwarmPlanBatch, isBusy: Bool, isDisabled: Bool) -> some View {
        let hasApprovablePlan = batch.hasApprovablePlan
        let hasUnstartable = batch.hasUnstartableSlice
        VStack(spacing: AgentFlowSpace.u2) {
            if !hasApprovablePlan {
                NaraNote(message: "계획 내용이 비어 있어 승인할 수 없어요.", tone: .neutral)
                    .accessibilityIdentifier("swarm-plan-empty-notice-\(batch.batchId)")
            } else if hasUnstartable {
                NaraNote(
                    message: batch.unstartableReasonKo ?? "시작할 수 없는 조각이 있어 승인할 수 없어요.",
                    tone: .warning
                )
                .accessibilityIdentifier("swarm-plan-unstartable-notice-\(batch.batchId)")
            }
            HStack(spacing: AgentFlowSpace.u2) {
                Button(isBusy ? "처리 중..." : "승인") {
                    guard hasApprovablePlan, !hasUnstartable, !isDisabled else { return }
                    Task {
                        await viewModel.approve(
                            batch: batch,
                            projectId: projectId,
                            authContextKey: authContextKey,
                            repository: repository,
                            canMutate: canMutatePlan,
                            onMutated: onMutated
                        )
                    }
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                .disabled(isDisabled || !hasApprovablePlan || hasUnstartable)
                .accessibilityIdentifier("swarm-plan-approve-\(batch.batchId)")

                Button("수정") {
                    openEditSheet(for: batch)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(isDisabled)
                .accessibilityIdentifier("swarm-plan-edit-\(batch.batchId)")
            }

            Button("거절") {
                requestRejectConfirmation(for: batch)
            }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .disabled(isDisabled)
            .accessibilityIdentifier("swarm-plan-reject-\(batch.batchId)")
        }
    }

    private func requestRejectConfirmation(for batch: SwarmPlanBatch) {
        guard viewModel.inFlightBatchId == nil, !viewModel.isLoading, viewModel.loadError == nil else { return }
        pendingRejectBatch = batch
    }

    private func openEditSheet(for batch: SwarmPlanBatch) {
        guard viewModel.inFlightBatchId == nil, !viewModel.isLoading, viewModel.loadError == nil else { return }
        if let sheetCoordinator {
            guard sheetCoordinator.presentSheet(id: Self.editSheetId) else { return }
            activeEditSheetId = Self.editSheetId
        }
        viewModel.clearActionFeedback()
        editingSlices = batch.slices.map(SwarmPlanSliceEdit.init(slice:))
        editingBatch = batch
    }

    private func closeEditSheet() {
        editingBatch = nil
        editingSlices = []
        if let sheetId = activeEditSheetId {
            activeEditSheetId = nil
            sheetCoordinator?.dismissSheet(id: sheetId)
        }
    }
}

public struct SwarmPlanSliceRow: View {
    @Environment(\.colorScheme) private var colorScheme
    private let slice: SwarmPlanSlice
    private let matchedTask: PmWorkTask?
    private let isProposed: Bool
    private let sliceIsUnknown: Bool
    private let canRetrySlice: Bool
    private let retryEnabled: Bool
    private let isRetrying: Bool
    private let onRetrySlice: (() -> Void)?

    public init(
        slice: SwarmPlanSlice,
        matchedTask: PmWorkTask? = nil,
        isProposed: Bool = false,
        sliceIsUnknown: Bool = false,
        canRetrySlice: Bool = false,
        retryEnabled: Bool = true,
        isRetrying: Bool = false,
        onRetrySlice: (() -> Void)? = nil
    ) {
        self.slice = slice
        self.matchedTask = matchedTask
        self.isProposed = isProposed
        self.sliceIsUnknown = sliceIsUnknown
        self.canRetrySlice = canRetrySlice
        self.retryEnabled = retryEnabled
        self.isRetrying = isRetrying
        self.onRetrySlice = onRetrySlice
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let displayedLabel = matchedTask?.statusLabelKo ?? slice.stateLabelKo
        let displayedTone = matchedTask.map { PmWorkTasksCopy.statusTone($0.status) } ?? slice.statusTone
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                Text(slice.ref)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: AgentFlowSpace.u1)
                StatusPill(text: displayedLabel, tone: displayedTone)
                    .accessibilityIdentifier("swarm-slice-status-\(slice.ref)")
            }

            if !slice.task.isEmpty {
                Text(PmWorkTaskTextSanitizer.sanitize(slice.task))
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }

            metadataLine(label: "도구", value: "\(slice.provider) · \(slice.model)", palette: palette)
            metadataLine(label: "노력", value: slice.effortDisplayLabel, palette: palette)

            if !slice.ownedPaths.isEmpty {
                metadataLine(label: "경로", value: slice.ownedPaths.joined(separator: ", "), palette: palette)
            }

            if !slice.acceptanceCommand.isEmpty {
                metadataLine(label: "확인 명령", value: slice.acceptanceCommand, palette: palette)
            }

            if let composition = slice.composition {
                let dispositionSuffix = composition.dispositionLabelKo.map { " · \($0)" } ?? ""
                let detail = "\(composition.label)\(dispositionSuffix) · \(composition.filename) · \(composition.sha256Prefix)"
                metadataLine(label: "흐름", value: detail, palette: palette)
            } else {
                metadataLine(label: "흐름", value: "없음", palette: palette)
            }

            if !isProposed && sliceIsUnknown {
                Text(SwarmPlanWorkTaskBridge.unknownSliceHintKo(canRetry: canRetrySlice))
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("swarm-slice-unknown-hint-\(slice.ref)")
            }

            if slice.startable == false || slice.blocked != nil {
                let blockedMessage = slice.blocked?.message.trimmingCharacters(in: .whitespacesAndNewlines)
                NaraNote(
                    message: "시작 불가",
                    reason: (blockedMessage?.isEmpty == false)
                        ? PmWorkTaskTextSanitizer.sanitize(blockedMessage!)
                        : "지금은 이 작업을 시작할 수 없어요.",
                    tone: .warning
                )
                .accessibilityIdentifier("swarm-slice-blocked-\(slice.ref)")
            }

            if canRetrySlice, let onRetrySlice {
                let retryTitle: String = {
                    if isRetrying { return "다시 시도 중..." }
                    if matchedTask?.canResume == true { return "이 작업 이어 하기" }
                    return "이 작업만 다시 시도"
                }()
                Button(retryTitle, action: onRetrySlice)
                    .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                    .disabled(!retryEnabled || isRetrying)
                    .accessibilityIdentifier("swarm-plan-slice-retry-\(slice.ref)")
            }
        }
        .accessibilityElement(children: .contain)
    }

    private func metadataLine(label: String, value: String, palette: AgentFlowPalette) -> some View {
        HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
            Text(label)
                .font(AgentFlowFont.xxxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
                .frame(minWidth: AgentFlowComponentSize.controlLg, alignment: .leading)
            Text(value)
                .font(AgentFlowFont.xxxs)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

struct SwarmPlanEditSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let batch: SwarmPlanBatch
    @Binding var slices: [SwarmPlanSliceEdit]
    let isSaving: Bool
    let canMutate: Bool
    let errorMessage: String?
    let onClose: () -> Void
    let onSave: () -> Void
    @FocusState private var focusedField: String?

    nonisolated static func canSaveEdits(
        slices: [SwarmPlanSliceEdit],
        canMutate: Bool,
        isSaving: Bool
    ) -> Bool {
        guard canMutate, !isSaving, !slices.isEmpty else { return false }
        return slices.allSatisfy { slice in
            let effortValid: Bool = {
                if case .set(let value) = slice.effort {
                    return !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                }
                return true
            }()
            let compositionValid: Bool = {
                if case .set(let value) = slice.composition {
                    return !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                }
                return true
            }()
            let commandValid = (slice.completion ?? "checks") != "checks"
                || !slice.acceptanceCommand.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            let trimmedTask = slice.task.trimmingCharacters(in: .whitespacesAndNewlines)
            let compactTask = trimmedTask.filter { !$0.isWhitespace }
            return !trimmedTask.isEmpty
                && compactTask != "{}"
                && !slice.provider.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                && !slice.model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                && effortValid
                && compositionValid
                && commandValid
        }
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraSheet(
            title: "병렬 계획 수정",
            onClose: {
                focusedField = nil
                onClose()
            },
            footerTitle: isSaving ? "저장 중..." : "수정 저장",
            isFooterDisabled: !Self.canSaveEdits(slices: slices, canMutate: canMutate, isSaving: isSaving),
            onFooterAction: {
                focusedField = nil
                onSave()
            }
        ) {
            editorContent(palette: palette)
        }
    }

    @ViewBuilder
    func editorContent(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
            if let errorMessage, !errorMessage.isEmpty {
                NaraNote(message: errorMessage, tone: .failed)
                    .accessibilityIdentifier("swarm-plan-edit-error")
            }
            ForEach(slices.indices, id: \.self) { index in
                if index > 0 {
                    AgentFlowGroupedRowDivider(leadingInset: 0)
                }
                sliceEditor(index: index, palette: palette)
            }
        }
        .padding(.top, AgentFlowSpace.u2)
    }

    @ViewBuilder
    private func sliceEditor(index: Int, palette: AgentFlowPalette) -> some View {
        let original = batch.slices.indices.contains(index) ? batch.slices[index] : nil
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text(slices[index].ref)
                .font(AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(palette.fg)

            labeledTextField(
                title: "작업 내용",
                placeholder: "작업 내용을 입력해 주세요",
                text: $slices[index].task,
                focusKey: "task-\(index)",
                axis: .vertical,
                palette: palette
            )

            labeledTextField(
                title: "실행 도구",
                placeholder: "예: claude",
                text: $slices[index].provider,
                focusKey: "provider-\(index)",
                palette: palette
            )

            labeledTextField(
                title: "모델",
                placeholder: "예: sonnet",
                text: $slices[index].model,
                focusKey: "model-\(index)",
                palette: palette
            )

            labeledTextField(
                title: "확인 명령",
                placeholder: "예: swift test",
                text: $slices[index].acceptanceCommand,
                focusKey: "cmd-\(index)",
                palette: palette
            )

            optionalFieldEditor(
                title: "노력 (\(original?.effortDisplayLabel ?? "기본"))",
                placeholder: "예: high",
                selection: $slices[index].effort,
                focusKey: "effort-\(index)",
                palette: palette
            )

            optionalFieldEditor(
                title: "흐름 (\(original?.composition?.label ?? "없음"))",
                placeholder: "예: .agent-flow/compositions/demo.yaml",
                selection: $slices[index].composition,
                focusKey: "composition-\(index)",
                palette: palette
            )
        }
    }

    private func labeledTextField(
        title: String,
        placeholder: String,
        text: Binding<String>,
        focusKey: String,
        axis: Axis = .horizontal,
        palette: AgentFlowPalette
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            Text(title)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
            TextField(placeholder, text: text, axis: axis)
                .textFieldStyle(.roundedBorder)
                .focused($focusedField, equals: focusKey)
        }
    }

    @ViewBuilder
    private func optionalFieldEditor(
        title: String,
        placeholder: String,
        selection: Binding<SwarmPlanOptionalEdit>,
        focusKey: String,
        palette: AgentFlowPalette
    ) -> some View {
        let modeBinding = Binding<Int>(
            get: {
                switch selection.wrappedValue {
                case .keep: return 0
                case .clear: return 1
                case .set: return 2
                }
            },
            set: { next in
                switch next {
                case 0: selection.wrappedValue = .keep
                case 1: selection.wrappedValue = .clear
                default:
                    if case .set = selection.wrappedValue { return }
                    selection.wrappedValue = .set("")
                }
            }
        )
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            Text(title)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
            Picker(title, selection: modeBinding) {
                Text("유지").tag(0)
                Text("지우기").tag(1)
                Text("변경").tag(2)
            }
            .labelsHidden()
            .pickerStyle(.segmented)
            if case .set(let value) = selection.wrappedValue {
                TextField(
                    placeholder,
                    text: Binding(
                        get: { value },
                        set: { selection.wrappedValue = .set($0) }
                    )
                )
                .textFieldStyle(.roundedBorder)
                .focused($focusedField, equals: focusKey)
            }
        }
    }
}
