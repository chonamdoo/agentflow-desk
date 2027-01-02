package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.OptionalFieldPatch
import com.agentflow.mobile.core.model.PlanApprovalGuard
import com.agentflow.mobile.core.model.PlanCompositionInfo
import com.agentflow.mobile.core.model.SwarmBatch
import com.agentflow.mobile.core.model.SwarmBatchState
import com.agentflow.mobile.core.model.SwarmSlice
import com.agentflow.mobile.core.model.SwarmSlicePatch
import com.agentflow.mobile.core.model.WorkTaskItem
import com.agentflow.mobile.core.model.WorkTaskUnblockTarget
import com.agentflow.mobile.core.model.effectiveKnownFailedRetryRefs
import com.agentflow.mobile.core.model.effectiveUnknownSwarmSliceCount
import com.agentflow.mobile.core.model.isEffectiveUnknownSwarmSlice
import com.agentflow.mobile.core.model.isSwarmSliceRetryAllowed
import com.agentflow.mobile.core.model.matchWorkTaskForSlice
import com.agentflow.mobile.core.model.sanitizeWorkTaskEvidenceText
import com.agentflow.mobile.ui.components.hidesScrollToEnd
import com.agentflow.mobile.viewmodel.PmWorkTasksUiState
import com.agentflow.mobile.viewmodel.SwarmPlanActions
import com.agentflow.mobile.viewmodel.SwarmPlanUiState

internal fun swarmPlanBlockedReason(
    canEdit: Boolean,
    authExpired: Boolean,
    isOffline: Boolean,
    estopActive: Boolean,
    hostMode: HostMode,
    isArchived: Boolean = false,
): String? = when {
    authExpired -> "기기 인증이 만료되어 계획을 변경할 수 없습니다."
    isOffline -> "오프라인 상태에서는 계획을 변경할 수 없습니다."
    isArchived -> "보관된 대화에서는 계획을 변경하거나 재시도할 수 없습니다."
    hostMode.isRestricted ->
        if (hostMode == HostMode.UNKNOWN) {
            "호스트 상태를 확인할 수 없어 계획을 변경할 수 없습니다."
        } else {
            "호스트 점검 중에는 계획을 변경할 수 없습니다."
        }
    !canEdit -> "보기만 권한(mobile:readonly)에서는 계획 조회만 가능합니다."
    estopActive -> "전체 정지 중에는 계획을 승인·수정·재시도할 수 없습니다."
    hostMode == HostMode.BOOT_HOLD ->
        "컴퓨터가 재개 대기 상태라 지금은 승인·수정·재시도할 수 없습니다."
    else -> null
}

private enum class OptionalEditMode(val labelKo: String) {
    KEEP("유지"),
    CLEAR("비우기"),
    SET("변경"),
}

private class SliceEditDraft(
    val ref: String,
    val usesChecks: Boolean,
    initialTask: String,
    initialOwnedPaths: List<String>,
    initialAcceptanceCommand: String,
    initialProvider: String,
    initialModel: String,
    val initialEffort: String?,
    val initialCompositionSelector: String?,
) {
    var task by mutableStateOf(initialTask)
    var ownedPathsText by mutableStateOf(initialOwnedPaths.joinToString("\n"))
    var acceptanceCommand by mutableStateOf(initialAcceptanceCommand)
    var provider by mutableStateOf(initialProvider)
    var model by mutableStateOf(initialModel)
    var effortMode by mutableStateOf(OptionalEditMode.KEEP)
    var effortText by mutableStateOf(initialEffort.orEmpty())
    var compositionMode by mutableStateOf(OptionalEditMode.KEEP)
    var compositionText by mutableStateOf(initialCompositionSelector.orEmpty())

    val parsedOwnedPaths: List<String>
        get() = ownedPathsText
            .split('\n', ',')
            .map { it.trim() }
            .filter { it.isNotEmpty() }

    fun toPatch(): SwarmSlicePatch {
        val effortPatch = when (effortMode) {
            OptionalEditMode.KEEP -> OptionalFieldPatch.Unchanged
            OptionalEditMode.CLEAR -> OptionalFieldPatch.Clear
            OptionalEditMode.SET -> OptionalFieldPatch.Set(effortText.trim())
        }
        val compositionPatch = if (!usesChecks) {
            OptionalFieldPatch.Unchanged
        } else {
            when (compositionMode) {
                OptionalEditMode.KEEP -> OptionalFieldPatch.Unchanged
                OptionalEditMode.CLEAR -> OptionalFieldPatch.Clear
                OptionalEditMode.SET -> OptionalFieldPatch.Set(compositionText.trim())
            }
        }
        return SwarmSlicePatch(
            ref = ref,
            task = task.trim(),
            ownedPaths = if (usesChecks) parsedOwnedPaths else emptyList(),
            acceptanceCommand = if (usesChecks) acceptanceCommand.trim() else "",
            provider = provider.trim(),
            model = model.trim(),
            effortChange = effortPatch,
            compositionChange = compositionPatch,
        )
    }

    val isValid: Boolean
        get() {
            val baseValid = PlanApprovalGuard.hasNonEmptyPlanText(task) &&
                provider.trim().isNotEmpty() &&
                model.trim().isNotEmpty() &&
                (effortMode != OptionalEditMode.SET || effortText.trim().isNotEmpty())
            if (!baseValid) return false
            if (!usesChecks) return true
            return parsedOwnedPaths.isNotEmpty() &&
                acceptanceCommand.trim().isNotEmpty() &&
                (compositionMode != OptionalEditMode.SET || compositionText.trim().isNotEmpty())
        }
}

@Composable
internal fun SwarmPlanSection(
    state: SwarmPlanUiState,
    canEdit: Boolean,
    authExpired: Boolean,
    isOffline: Boolean,
    estopActive: Boolean,
    hostMode: HostMode,
    actions: SwarmPlanActions,
    modifier: Modifier = Modifier,
    onUnblock: ((WorkTaskUnblockTarget) -> Unit)? = null,
    workTasksState: PmWorkTasksUiState? = null,
    onRefreshWorkTasks: (() -> Unit)? = null,
    onResumeWorkTask: ((WorkTaskItem) -> Unit)? = null,
    isArchived: Boolean = false,
) {
    val activeWorkTasks = workTasksState?.takeIf { it.available || it.loadError != null }
    val sharedTasks = activeWorkTasks?.takeIf { it.available }?.snapshot?.tasks
    val workTasksLoadFailed = activeWorkTasks != null && activeWorkTasks.loadError != null
    val workTasksPending = activeWorkTasks != null &&
        !workTasksLoadFailed &&
        (activeWorkTasks.isLoading || (activeWorkTasks.available && activeWorkTasks.snapshot == null))
    val workTasksBusy = activeWorkTasks != null && activeWorkTasks.inFlightTaskIds.isNotEmpty()
    val workTasksLocked = workTasksPending || workTasksLoadFailed || workTasksBusy
    if (state.batches.isEmpty() && state.loadError == null && !state.isLoading && !workTasksLoadFailed) {
        return
    }
    val tokens = AgentFlowTokens.colors
    val sheetController = LocalNaraSheetController.current
    val displayedCompositionKeys = remember(state.hostId, state.projectId) { mutableStateMapOf<String, Boolean>() }
    var editingBatch by remember(state.hostId, state.projectId) { mutableStateOf<SwarmBatch?>(null) }
    var rejectingBatch by remember(state.hostId, state.projectId) { mutableStateOf<SwarmBatch?>(null) }
    var activeRejectAlertSpec by remember { mutableStateOf<NaraAlertSpec?>(null) }

    val effectiveCanEdit = canEdit && state.canEdit && !isArchived
    val blockedReason = swarmPlanBlockedReason(
        canEdit = effectiveCanEdit,
        authExpired = authExpired,
        isOffline = isOffline,
        estopActive = estopActive,
        hostMode = hostMode,
        isArchived = isArchived,
    )
    val canMutateNormal = blockedReason == null && hostMode == HostMode.NORMAL
    val canReject = effectiveCanEdit &&
        !authExpired &&
        !isOffline &&
        !isArchived &&
        (hostMode == HostMode.NORMAL || hostMode == HostMode.BOOT_HOLD)

    val latestBatches by rememberUpdatedState(state.batches)
    val latestCanReject by rememberUpdatedState(canReject)
    val latestAuthExpired by rememberUpdatedState(authExpired)

    fun dismissSharedRejectAlert() {
        val openedSpec = activeRejectAlertSpec
        activeRejectAlertSpec = null
        if (openedSpec != null && sheetController != null && sheetController.activeAlert === openedSpec) {
            sheetController.dismissAlert()
        }
    }

    LaunchedEffect(authExpired, state.hostId, state.projectId, state.batches, canReject, rejectingBatch, sheetController) {
        if (authExpired) {
            editingBatch = null
            rejectingBatch = null
            dismissSharedRejectAlert()
            return@LaunchedEffect
        }
        val opened = rejectingBatch
        if (opened == null) {
            dismissSharedRejectAlert()
            return@LaunchedEffect
        }
        val liveBatch = state.batches.firstOrNull { it.batchId == opened.batchId }
        val rejectStillValid = canReject &&
            liveBatch != null &&
            liveBatch.state == SwarmBatchState.PROPOSED &&
            liveBatch.planSha == opened.planSha
        if (!rejectStillValid) {
            rejectingBatch = null
            dismissSharedRejectAlert()
        }
    }

    DisposableEffect(sheetController) {
        onDispose {
            val openedSpec = activeRejectAlertSpec
            activeRejectAlertSpec = null
            if (openedSpec != null && sheetController != null && sheetController.activeAlert === openedSpec) {
                sheetController.dismissAlert()
            }
        }
    }

    val liveEditingBatch = editingBatch?.let { opened ->
        state.batches.firstOrNull { it.batchId == opened.batchId }
    }
    val editStaleReason = editingBatch?.let { opened ->
        when {
            liveEditingBatch == null ->
                "계획이 목록에서 사라져 저장할 수 없습니다. 시트를 닫고 최신 상태를 확인해 주세요."
            liveEditingBatch.state != SwarmBatchState.PROPOSED ->
                "계획 상태가 '${liveEditingBatch.state.labelKo}'로 바뀌어 수정할 수 없습니다."
            liveEditingBatch.planSha != opened.planSha ->
                "다른 곳에서 계획이 수정되어 버전이 다릅니다. 시트를 닫고 최신 계획을 다시 열어 주세요."
            else -> null
        }
    }

    val confirmRejectIfLive: (SwarmBatch) -> Unit = { batch ->
        activeRejectAlertSpec = null
        rejectingBatch = null
        val current = latestBatches.firstOrNull { it.batchId == batch.batchId }
        if (!latestAuthExpired &&
            latestCanReject &&
            current != null &&
            current.state == SwarmBatchState.PROPOSED &&
            current.planSha == batch.planSha
        ) {
            actions.onReject(batch)
        }
    }

    val openRejectConfirm: (SwarmBatch) -> Unit = { batch ->
        val spec = NaraAlertSpec(
            title = "계획을 거절할까요?",
            body = "계획 ${batch.batchId} (${batch.slices.size}개 작업)을 거절하면 실행되지 않습니다.",
            confirmLabel = "거절",
            cancelLabel = "취소",
            onConfirm = { confirmRejectIfLive(batch) },
            onDismiss = {
                activeRejectAlertSpec = null
                rejectingBatch = null
            },
        )
        if (sheetController != null) {
            if (sheetController.openAlert(spec)) {
                activeRejectAlertSpec = spec
                rejectingBatch = batch
            }
        } else {
            rejectingBatch = batch
        }
    }

    if (sheetController == null) {
        rejectingBatch?.let { batch ->
            val spec = NaraAlertSpec(
                title = "계획을 거절할까요?",
                body = "계획 ${batch.batchId} (${batch.slices.size}개 작업)을 거절하면 실행되지 않습니다.",
                confirmLabel = "거절",
                cancelLabel = "취소",
                onConfirm = { confirmRejectIfLive(batch) },
                onDismiss = { rejectingBatch = null },
            )
            NaraAlert(
                spec = spec,
                onConfirm = { confirmRejectIfLive(batch) },
                onDismiss = { rejectingBatch = null },
            )
        }
    }

    editingBatch?.let { batch ->
        SwarmPlanEditSheet(
            batch = batch,
            isSaving = batch.batchId in state.inFlightBatchIds,
            canMutate = canMutateNormal,
            staleReason = editStaleReason,
            errorMessage = state.batchErrors[batch.batchId],
            onDismiss = { editingBatch = null },
            onSave = { slices ->
                val current = state.batches.firstOrNull { it.batchId == batch.batchId }
                if (canMutateNormal &&
                    current != null &&
                    current.state == SwarmBatchState.PROPOSED &&
                    current.planSha == batch.planSha
                ) {
                    actions.onRevise(batch, batch.baseOid, slices) {
                        editingBatch = null
                    }
                }
            },
        )
    }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("swarm-plan-section"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "작업 계획",
                style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                color = tokens.fg,
            )
            SecondaryActionButton(
                label = "새로고침",
                onClick = {
                    actions.onRefresh()
                    onRefreshWorkTasks?.invoke()
                },
                enabled = !state.isLoading && !workTasksPending && !authExpired,
                modifier = Modifier.testTag("swarm-plan-refresh"),
            )
        }

        if (state.loadError != null) {
            NaraNote(
                title = "계획을 불러오지 못했어요",
                reason = state.loadError,
                actionLabel = if (authExpired) null else "다시 시도",
                onAction = if (authExpired) null else actions.onRefresh,
                isError = true,
                modifier = Modifier.testTag("swarm-plan-load-error"),
            )
        }

        if (workTasksLoadFailed) {
            NaraNote(
                title = "작업 목록 정본을 불러오지 못했어요",
                reason = "작업 목록 정본을 불러오지 못해 스웜 실행·재시도를 잠갔어요. 새로고침 후 다시 확인하세요.",
                actionLabel = if (authExpired || onRefreshWorkTasks == null) null else "다시 시도",
                onAction = if (authExpired) null else onRefreshWorkTasks,
                isError = true,
                modifier = Modifier.testTag("swarm-work-tasks-load-error"),
            )
        }

        if (blockedReason != null) {
            NaraNote(
                title = if (canReject) "실행 제한 안내" else "읽기 전용 안내",
                reason = blockedReason,
                isError = false,
                modifier = Modifier.testTag("swarm-plan-blocked-note"),
            )
        }

        activeWorkTasks?.actionError?.let { err ->
            NaraNote(
                title = "작업 재시도 오류",
                reason = err,
                isError = true,
                modifier = Modifier.testTag("swarm-work-task-action-error"),
            )
        }

        activeWorkTasks?.actionNotice?.let { notice ->
            NaraNote(
                title = "작업 상태 안내",
                reason = notice,
                isError = false,
                modifier = Modifier.testTag("swarm-work-task-action-notice"),
            )
        }

        if (state.isLoading && state.batches.isEmpty()) {
            Text(
                text = "작업 계획을 불러오는 중…",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }

        state.batches.forEach { batch ->
            val inFlight = batch.batchId in state.inFlightBatchIds
            val compositionsReady = displayedCompositionKeys[batch.compositionKey] == true
            val bulkRetryRefs = if (batch.canApproveOrReviseOrReject) {
                emptyList()
            } else {
                effectiveKnownFailedRetryRefs(batch, sharedTasks)
            }
            val unknownCount = if (batch.canApproveOrReviseOrReject) {
                0
            } else {
                effectiveUnknownSwarmSliceCount(batch, sharedTasks)
            }
            SwarmPlanCard(
                batch = batch,
                sharedTasks = sharedTasks,
                bulkRetryRefs = bulkRetryRefs,
                unknownCount = unknownCount,
                inFlight = inFlight || workTasksBusy,
                canApproveOrReviseOrRetry = canMutateNormal && !inFlight && !workTasksLocked,
                canReject = canReject && !inFlight && !workTasksLocked,
                errorMessage = state.batchErrors[batch.batchId],
                noticeMessage = state.batchNotices[batch.batchId],
                hasWorkTaskResume = onResumeWorkTask != null,
                onCompositionsDisplayed = {
                    displayedCompositionKeys[batch.compositionKey] = true
                },
                onApprove = {
                    val shown = if (batch.hasAnyComposition) {
                        displayedCompositionKeys[batch.compositionKey] == true
                    } else {
                        false
                    }
                    actions.onApprove(batch, shown)
                },
                onEdit = { editingBatch = batch },
                onReject = { openRejectConfirm(batch) },
                onRetry = {
                    if (bulkRetryRefs.isNotEmpty() && !workTasksLocked && canMutateNormal && !inFlight) {
                        actions.onRetry(batch, bulkRetryRefs)
                    }
                },
                onRetrySlice = { slice, matchedTask ->
                    if (!workTasksLocked &&
                        canMutateNormal &&
                        !inFlight &&
                        isSwarmSliceRetryAllowed(slice, matchedTask, hasWorkTaskResume = onResumeWorkTask != null)
                    ) {
                        if (matchedTask?.canResume == true && onResumeWorkTask != null) {
                            onResumeWorkTask(matchedTask)
                        } else {
                            actions.onRetry(batch, listOf(slice.ref))
                        }
                    }
                },
                compositionsDisplayed = compositionsReady,
                onUnblock = onUnblock,
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SwarmPlanCard(
    batch: SwarmBatch,
    sharedTasks: List<WorkTaskItem>?,
    bulkRetryRefs: List<String>,
    unknownCount: Int,
    inFlight: Boolean,
    canApproveOrReviseOrRetry: Boolean,
    canReject: Boolean,
    errorMessage: String?,
    noticeMessage: String?,
    hasWorkTaskResume: Boolean,
    compositionsDisplayed: Boolean,
    onCompositionsDisplayed: () -> Unit,
    onApprove: () -> Unit,
    onEdit: () -> Unit,
    onReject: () -> Unit,
    onRetry: () -> Unit,
    onRetrySlice: (SwarmSlice, WorkTaskItem?) -> Unit,
    onUnblock: ((WorkTaskUnblockTarget) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val slicesWithComposition = remember(batch.batchId, batch.planSha, batch.slices) {
        batch.slices.filter { it.composition != null }
    }
    LaunchedEffect(batch.batchId, batch.planSha, slicesWithComposition.size) {
        if (slicesWithComposition.isNotEmpty()) {
            onCompositionsDisplayed()
        }
    }

    DsCard(
        modifier = Modifier
            .fillMaxWidth()
            .hidesScrollToEnd(batch.state == SwarmBatchState.PROPOSED)
            .testTag("swarm-plan-card-${batch.batchId}"),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
            ) {
                Text(
                    text = "계획 ${batch.batchId}",
                    style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                    color = tokens.fg,
                )
                Text(
                    text = "작업 ${batch.slices.size}건 · sha ${batch.planSha.take(12)}",
                    style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg3,
                )
            }
            StatusPill(text = batch.state.labelKo, tone = batch.state.tone)
        }

        if (errorMessage != null) {
            NoticeBox(
                title = "계획 처리 실패",
                body = errorMessage,
                tone = NoticeTone.DANGER,
                modifier = Modifier.testTag("swarm-plan-error-${batch.batchId}"),
            )
        } else if (noticeMessage != null) {
            NoticeBox(
                title = "안내",
                body = noticeMessage,
                tone = NoticeTone.INFO,
                modifier = Modifier.testTag("swarm-plan-notice-${batch.batchId}"),
            )
        }

        val scopeIssues = buildList {
            batch.scope.degraded?.let { add("측정 저하: $it") }
            batch.scope.conflicts.forEach { conflict ->
                val paths = conflict.overlappingPaths.joinToString(", ")
                add(if (paths.isNotEmpty()) "${conflict.runA}↔${conflict.runB}: $paths" else "${conflict.runA}↔${conflict.runB}")
            }
            batch.scope.scopeDrift.forEach { drift ->
                add("${drift.path} (${drift.kind})")
            }
        }
        if (scopeIssues.isNotEmpty()) {
            NoticeBox(
                title = "변경 범위 확인 필요",
                body = scopeIssues.joinToString("\n"),
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("swarm-plan-scope-warn-${batch.batchId}"),
            )
        }

        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            batch.slices.forEach { slice ->
                val matchedTask = matchWorkTaskForSlice(sharedTasks, batch.batchId, slice)
                val sliceIsUnknown = !batch.canApproveOrReviseOrReject &&
                    isEffectiveUnknownSwarmSlice(slice, matchedTask)
                val sliceCanRetry = !batch.canApproveOrReviseOrReject &&
                    batch.state != SwarmBatchState.REJECTED &&
                    batch.state != SwarmBatchState.COMPLETED &&
                    isSwarmSliceRetryAllowed(slice, matchedTask, hasWorkTaskResume = hasWorkTaskResume)
                SwarmSliceRow(
                    slice = slice,
                    matchedTask = matchedTask,
                    isProposed = batch.canApproveOrReviseOrReject,
                    sliceIsUnknown = sliceIsUnknown,
                    sliceCanRetry = sliceCanRetry,
                    retryEnabled = canApproveOrReviseOrRetry,
                    onRetrySlice = { onRetrySlice(slice, matchedTask) },
                )
            }
        }

        if (!batch.canApproveOrReviseOrReject && unknownCount > 0) {
            Text(
                text = "상태를 확인하지 못한 작업 ${unknownCount}건은 일괄 재시도에서 제외됩니다.",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
                modifier = Modifier.testTag("swarm-batch-unknown-count-${batch.batchId}"),
            )
        }

        if (batch.state == SwarmBatchState.PROPOSED && batch.warnings.isNotEmpty()) {
            val primaryCode = batch.warnings.first().code
            val mergedBody = batch.warnings
                .map { sanitizeWorkTaskEvidenceText(it.message) }
                .filter { it.isNotBlank() }
                .distinct()
                .joinToString("\n")
            val distinctUnblocks = batch.warnings.mapNotNull { it.unblock }.distinct()
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("swarm-batch-warning-$primaryCode"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                NaraNote(
                    title = "실행 전 안내",
                    reason = mergedBody,
                    tone = NoticeTone.WARN,
                    modifier = Modifier.testTag("swarm-batch-warnings-consolidated"),
                )
                if (distinctUnblocks.isNotEmpty() && onUnblock != null) {
                    distinctUnblocks.forEach { target ->
                        SecondaryActionButton(
                            label = target.labelKo,
                            onClick = { onUnblock(target) },
                            modifier = Modifier.testTag("pm-unblock-${target.wire}"),
                        )
                    }
                }
            }
        }

        if (batch.hasAnyComposition && !compositionsDisplayed && batch.canApproveOrReviseOrReject) {
            Text(
                text = "작업 흐름 정보를 확인하는 중…",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }

        val anySliceCanRetry = !batch.canApproveOrReviseOrReject &&
            batch.state != SwarmBatchState.REJECTED &&
            batch.state != SwarmBatchState.COMPLETED &&
            batch.slices.any { slice ->
                val matchedTask = matchWorkTaskForSlice(sharedTasks, batch.batchId, slice)
                isSwarmSliceRetryAllowed(slice, matchedTask, hasWorkTaskResume = hasWorkTaskResume)
            }
        val canBatchBulkRetry = !batch.canApproveOrReviseOrReject &&
            batch.state != SwarmBatchState.REJECTED &&
            batch.state != SwarmBatchState.COMPLETED &&
            bulkRetryRefs.isNotEmpty()
        if (batch.canApproveOrReviseOrReject) {
            if (!batch.hasApprovablePlan) {
                NoticeBox(
                    title = "빈 계획 승인 차단",
                    body = PlanApprovalGuard.EMPTY_PLAN_BLOCKED_REASON_KO,
                    tone = NoticeTone.WARN,
                    modifier = Modifier.testTag("swarm-plan-empty-guard-${batch.batchId}"),
                )
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                PrimaryActionButton(
                    label = if (inFlight) "처리 중…" else "승인",
                    onClick = onApprove,
                    enabled = canApproveOrReviseOrRetry &&
                        batch.hasApprovablePlan &&
                        !batch.hasUnstartableSlice &&
                        (!batch.hasAnyComposition || compositionsDisplayed),
                    modifier = Modifier
                        .weight(1f)
                        .testTag("swarm-plan-approve-${batch.batchId}"),
                )
                SecondaryActionButton(
                    label = "수정",
                    onClick = onEdit,
                    enabled = canApproveOrReviseOrRetry,
                    modifier = Modifier
                        .weight(1f)
                        .testTag("swarm-plan-edit-${batch.batchId}"),
                )
            }
            SecondaryActionButton(
                label = "거절",
                onClick = onReject,
                enabled = canReject,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("swarm-plan-reject-${batch.batchId}"),
            )
        } else if (canBatchBulkRetry) {
            PrimaryActionButton(
                label = if (inFlight) "재시도 중…" else "다시 시도",
                onClick = onRetry,
                enabled = canApproveOrReviseOrRetry,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("swarm-plan-retry-${batch.batchId}"),
            )
        } else if (batch.state == SwarmBatchState.PARTIAL_FAILURE && !anySliceCanRetry) {
            Text(
                text = "다시 시도할 수 있는 작업이 없습니다.",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        } else if (batch.state == SwarmBatchState.UNKNOWN) {
            Text(
                text = "계획 상태를 확인하지 못했습니다. 새로고침해 주세요.",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SwarmSliceRow(
    slice: SwarmSlice,
    matchedTask: WorkTaskItem?,
    isProposed: Boolean,
    sliceIsUnknown: Boolean,
    sliceCanRetry: Boolean,
    retryEnabled: Boolean,
    onRetrySlice: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val displayedLabel = matchedTask?.displayStatusLabelKo ?: slice.status.labelKo
    val displayedTone = matchedTask?.displayStatusTone ?: slice.status.tone
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("swarm-plan-slice-${slice.ref}"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = slice.title?.takeIf { it.isNotBlank() } ?: slice.ref,
                style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Medium),
                color = tokens.fg,
                modifier = Modifier.weight(1f),
            )
            StatusPill(
                text = displayedLabel,
                tone = displayedTone,
                modifier = Modifier.testTag("swarm-slice-status-${slice.ref}"),
            )
        }
        if (sliceCanRetry) {
            SecondaryActionButton(
                label = "이 작업 다시 시도",
                onClick = onRetrySlice,
                enabled = retryEnabled,
                modifier = Modifier.testTag("swarm-slice-retry-${slice.ref}"),
            )
        }
        if (slice.task.isNotBlank()) {
            Text(
                text = slice.task,
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg2,
            )
        }
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            MonoTag(slice.ref)
            if (!slice.usesChecks) MonoTag(slice.effectiveCompletion)
            MonoTag(slice.provider.trim().ifEmpty { "프로바이더: 지정 안 함" })
            MonoTag(slice.model.trim().ifEmpty { "모델: 지정 안 함" })
            slice.effort?.takeIf { it.isNotBlank() }?.let { MonoTag("effort:$it") }
        }
        if (slice.usesChecks && slice.ownedPaths.isNotEmpty()) {
            Text(
                text = "경로: ${slice.ownedPaths.joinToString(", ")}",
                style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                color = tokens.fg3,
            )
        }
        if (slice.usesChecks && slice.acceptanceCommand.isNotBlank()) {
            Text(
                text = "검증: ${slice.acceptanceCommand}",
                style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                color = tokens.fg3,
            )
        }
        if (slice.usesChecks) {
            val composition = slice.composition
            if (composition != null) {
                SwarmCompositionCard(sliceRef = slice.ref, composition = composition)
            } else {
                Text(
                    text = "작업 흐름: 지정 안 함",
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.fg3,
                    modifier = Modifier.testTag("swarm-plan-composition-empty-${slice.ref}"),
                )
            }
        }
        if (!isProposed && sliceIsUnknown) {
            Text(
                text = if (sliceCanRetry) {
                    "상태를 확인하지 못했습니다. 중복 실행 위험을 확인한 뒤 개별 재시도해 주세요."
                } else {
                    "상태를 확인하지 못해 자동 재시도를 잠갔습니다."
                },
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
                modifier = Modifier.testTag("swarm-slice-unknown-hint-${slice.ref}"),
            )
        }
        if (slice.startable == false || slice.blocked != null) {
            NoticeBox(
                title = "시작 불가",
                body = slice.blocked?.message?.takeIf { it.isNotBlank() }?.let(::sanitizeWorkTaskEvidenceText)
                    ?: "지금은 이 작업을 시작할 수 없어요.",
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("swarm-slice-blocked-${slice.ref}"),
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SwarmCompositionCard(
    sliceRef: String,
    composition: PlanCompositionInfo,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.s2, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s2u)
            .testTag("swarm-plan-composition-$sliceRef"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        Text(
            text = "작업 흐름: ${composition.label.trim().ifEmpty { composition.selector.trim() }.ifEmpty { "지정 안 함" }}",
            style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
            color = tokens.fg,
        )
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            if (composition.selector.isNotBlank()) MonoTag(composition.selector)
            composition.disposition?.takeIf { it.isNotBlank() }?.let { MonoTag(it) }
            composition.fileName?.let { MonoTag(it) }
            if (composition.sha256Short.isNotBlank()) MonoTag(composition.sha256Short)
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SwarmPlanEditSheet(
    batch: SwarmBatch,
    isSaving: Boolean,
    canMutate: Boolean,
    staleReason: String?,
    errorMessage: String?,
    onDismiss: () -> Unit,
    onSave: (List<SwarmSlicePatch>) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val drafts = remember(batch.batchId, batch.planSha) {
        batch.slices.map { slice ->
            SliceEditDraft(
                ref = slice.ref,
                usesChecks = slice.usesChecks,
                initialTask = slice.task,
                initialOwnedPaths = slice.ownedPaths,
                initialAcceptanceCommand = slice.acceptanceCommand,
                initialProvider = slice.provider,
                initialModel = slice.model,
                initialEffort = slice.effort,
                initialCompositionSelector = slice.composition?.selector,
            )
        }
    }
    val allValid = drafts.isNotEmpty() && drafts.all { it.isValid }
    val canSave = !isSaving && allValid && canMutate && staleReason == null
    val fieldShape = RoundedCornerShape(AgentFlowRadius.md)
    val fieldColors = OutlinedTextFieldDefaults.colors(
        focusedTextColor = tokens.fg,
        unfocusedTextColor = tokens.fg,
        focusedBorderColor = tokens.action,
        unfocusedBorderColor = tokens.line2,
        focusedContainerColor = tokens.s1,
        unfocusedContainerColor = tokens.s1,
    )

    NaraSheet(
        title = "계획 수정",
        onDismiss = onDismiss,
        sheetId = "swarm-plan-edit-${batch.batchId}",
        primaryLabel = if (isSaving) "저장 중…" else "수정 저장",
        primaryEnabled = canSave,
        onPrimary = {
            if (canSave) {
                onSave(drafts.map { it.toPatch() })
            }
        },
        modifier = Modifier.testTag("swarm-plan-edit-sheet"),
    ) {
        if (staleReason != null) {
            NoticeBox(
                title = "최신 계획 확인 필요",
                body = staleReason,
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("swarm-plan-edit-stale"),
            )
        }
        if (errorMessage != null) {
            NoticeBox(
                title = "수정 실패",
                body = errorMessage,
                tone = NoticeTone.DANGER,
            )
        }
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f, fill = false)
                .verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        ) {
            Text(
                text = "effort와 작업 흐름은 바꾸지 않으면 유지됩니다. 지우려면 비우기를 선택하세요.",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
            drafts.forEach { draft ->
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("swarm-plan-edit-slice-${draft.ref}"),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                    Text(
                        text = draft.ref,
                        style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                        color = tokens.fg,
                    )
                    OutlinedTextField(
                        value = draft.task,
                        onValueChange = { draft.task = it },
                        label = { Text("작업 내용") },
                        shape = fieldShape,
                        colors = fieldColors,
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("swarm-plan-edit-task-${draft.ref}"),
                    )
                    OutlinedTextField(
                        value = draft.provider,
                        onValueChange = { draft.provider = it },
                        label = { Text("프로바이더") },
                        singleLine = true,
                        shape = fieldShape,
                        colors = fieldColors,
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("swarm-plan-edit-provider-${draft.ref}"),
                    )
                    OutlinedTextField(
                        value = draft.model,
                        onValueChange = { draft.model = it },
                        label = { Text("모델") },
                        singleLine = true,
                        shape = fieldShape,
                        colors = fieldColors,
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("swarm-plan-edit-model-${draft.ref}"),
                    )
                    if (draft.usesChecks) {
                        OutlinedTextField(
                            value = draft.ownedPathsText,
                            onValueChange = { draft.ownedPathsText = it },
                            label = { Text("소유 경로 (줄바꿈 또는 쉼표 구분)") },
                            shape = fieldShape,
                            colors = fieldColors,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("swarm-plan-edit-paths-${draft.ref}"),
                        )
                        OutlinedTextField(
                            value = draft.acceptanceCommand,
                            onValueChange = { draft.acceptanceCommand = it },
                            label = { Text("검증 명령") },
                            singleLine = true,
                            shape = fieldShape,
                            colors = fieldColors,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("swarm-plan-edit-acceptance-${draft.ref}"),
                        )
                    }
                    OptionalFieldEditor(
                        label = "effort",
                        currentSummary = draft.initialEffort ?: "없음",
                        mode = draft.effortMode,
                        value = draft.effortText,
                        tagPrefix = "swarm-plan-edit-effort-${draft.ref}",
                        onModeChange = { draft.effortMode = it },
                        onValueChange = { draft.effortText = it },
                    )
                    if (draft.usesChecks) {
                        OptionalFieldEditor(
                            label = "작업 흐름 (selector)",
                            currentSummary = draft.initialCompositionSelector ?: "없음",
                            mode = draft.compositionMode,
                            value = draft.compositionText,
                            tagPrefix = "swarm-plan-edit-composition-${draft.ref}",
                            onModeChange = { draft.compositionMode = it },
                            onValueChange = { draft.compositionText = it },
                        )
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun OptionalFieldEditor(
    label: String,
    currentSummary: String,
    mode: OptionalEditMode,
    value: String,
    tagPrefix: String,
    onModeChange: (OptionalEditMode) -> Unit,
    onValueChange: (String) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val fieldShape = RoundedCornerShape(AgentFlowRadius.md)
    val fieldColors = OutlinedTextFieldDefaults.colors(
        focusedTextColor = tokens.fg,
        unfocusedTextColor = tokens.fg,
        focusedBorderColor = tokens.action,
        unfocusedBorderColor = tokens.line2,
        focusedContainerColor = tokens.s1,
        unfocusedContainerColor = tokens.s1,
    )
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
        Text(
            text = "$label (현재: $currentSummary)",
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg2,
        )
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            OptionalEditMode.entries.forEach { option ->
                if (mode == option) {
                    PrimaryActionButton(
                        label = option.labelKo,
                        onClick = { onModeChange(option) },
                        modifier = Modifier.testTag("$tagPrefix-${option.name.lowercase()}"),
                    )
                } else {
                    SecondaryActionButton(
                        label = option.labelKo,
                        onClick = { onModeChange(option) },
                        modifier = Modifier.testTag("$tagPrefix-${option.name.lowercase()}"),
                    )
                }
            }
        }
        if (mode == OptionalEditMode.SET) {
            val isBlankSet = value.trim().isEmpty()
            OutlinedTextField(
                value = value,
                onValueChange = onValueChange,
                label = { Text(label) },
                isError = isBlankSet,
                supportingText = if (isBlankSet) {
                    { Text("변경할 값을 입력하거나 비우기를 선택하세요.") }
                } else {
                    null
                },
                singleLine = true,
                shape = fieldShape,
                colors = fieldColors,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("$tagPrefix-input"),
            )
        }
    }
}
